"""Writes library/sources/*.json: how Kanade turns free collections of recordings into instruments, once the user has fetched
them from their makers. No recordings come with Kanade. The collections are VSCO 2 Community Edition and the Versilian Community
Sample Library (both CC0, Versilian Studios).

    python make_recipes.py <folder of VSCO-2-CE> <folder of VCSL> [instrument ...]

For each recording it says where the note begins and ends, how far it is out of tune, how loud it must be made, and which part
can go round without being noticed, so that notes can be held as long as wanted. Needs numpy and soundfile.
"""
import hashlib, json, os, re, sys
from multiprocessing import Pool
import numpy as np, soundfile as sf
from instruments import VSCO, VCSL

HERE = os.path.dirname(os.path.abspath(__file__))
def regions(root, name):
    text = re.sub(r'//.*', '', open(os.path.join(root, name + '.sfz'), encoding='latin1').read())
    folder = re.search(r'default_path=(.*)', text)
    folder = folder[1].strip().replace('\\', '/') if folder else ''
    for r in text.split('<region>')[1:]:
        o = dict(re.findall(r'^\s*(\w+)=(.*?)\s*$', r, re.M))
        o['path'] = os.path.join(root, folder + o['sample'].replace('\\', '/'))
        yield o


def pitch(path):
    """The key that sounds, whatever octave the name means."""
    x, rate = sf.read(path, dtype='float32', always_2d=True)
    x = x.mean(1)
    loud = int(np.argmax(np.convolve(x**2, np.ones(2048), 'same')))
    x = x[loud:loud + rate // 2]
    s = np.abs(np.fft.rfft(x * np.hanning(len(x)), 1 << 18))**2
    r = np.fft.irfft(s)[:rate // 40]
    r = r / r[0]
    low = rate // 4500
    first = low + int(np.argmax(r[low:] < 0.3))
    top = r[first:].max()
    i = first + next(i for i in range(1, len(r) - first - 1) if r[first + i] > 0.85 * top and r[first + i] >= r[first + i - 1] and r[first + i] >= r[first + i + 1])
    return 69 + 12 * np.log2(rate / i / 440)


def named(root, folder, strengths):
    """The same as `regions`, for files that only have a note in their name."""
    names = sorted(os.listdir(os.path.join(root, folder)))
    for i, s in enumerate(strengths):
        keys, by_all = {}, []
        for f in names:
            m = re.search(r'(?:^|_)([A-G]#?)(\d)(?=[_.])', f)
            if not m or s not in f or not f.lower().endswith('.wav'): continue
            k = 12 * int(m[2]) + ['C', 'C#', 'D', 'D#', 'E', 'F', 'F#', 'G', 'G#', 'A', 'A#', 'B'].index(m[1]) + 12
            p = os.path.join(root, folder, f)
            by = 12 * round((pitch(p) - k) / 12)
            by_all.append(by)
            keys.setdefault(k, []).append(p)
        # All names mean the same octave, so the most count.
        by = max(set(by_all), key=by_all.count)
        keys = {k + by: v for k, v in keys.items()}
        l = sorted(keys)
        for j, k in enumerate(l):
            low = (l[j - 1] + k) // 2 + 1 if j else k - 5
            high = (k + l[j + 1]) // 2 if j + 1 < len(l) else k + 5
            n = len(strengths)
            for p in keys[k]: yield dict(path=p, lokey=low, hikey=high, pitch_keycenter=k, lovel=128 * i // n, hivel=128 * (i + 1) // n - 1)


def loudness(x, rate):
    """Without the deepest parts, which ears hardly count."""
    f = np.fft.rfftfreq(len(x), 1 / rate)
    s = np.abs(np.fft.rfft(x.mean(1))) ** 2 * (f**2 / (f**2 + 150.0**2)) * (1 + 1.5 * f**2 / (f**2 + 2000.0**2))
    return 10 * np.log10(2 * s.sum() / len(x) ** 2 + 1e-12)


def off_tune(x, rate, key, most):
    """In semitones, for what is plucked or struck. The overtones of strings and bars lie too high, so there only the lowest count."""
    n = min(len(x), rate * 3)
    s = np.abs(np.fft.rfft(x[:n].mean(1) * np.hanning(n), 1 << 19))
    f = np.fft.rfftfreq(1 << 19, 1 / rate)
    hz = 440 * 2 ** ((key - 69) / 12)
    many = [k for k in ([1] if hz > 200 else [1, 2]) if hz * k < 9000]
    cents = np.arange(-80, 81, 2)
    power = [sum(np.interp(hz * k * 2 ** (c / 1200), f, s) / k**0.5 for k in many) for c in cents]
    best = cents[int(np.argmax(power))] / 100
    # So far off, something else was found, such as the stretched overtones of a deep piano string.
    return best if abs(best) < most else 0.0


def off_drum(x, rate, key):
    """In semitones, for a kettle drum, of which the first three tones that carry its pitch are about 1, 1.5 and 2 apart."""
    x = x[int(0.25 * rate):int(4 * rate)].mean(1)
    s = np.abs(np.fft.rfft(x * np.hanning(len(x)), 1 << 19))**2
    f = np.fft.rfftfreq(1 << 19, 1 / rate)
    hz = 440 * 2 ** ((key - 69) / 12)
    cents = np.arange(-190, 191, 2)
    wide = 2 ** (np.arange(-24, 25, 4) / 1200)
    each = np.array([[np.interp(hz * k * 2 ** (c / 1200) * wide, f, s).mean() for c in cents] for k in (1, 1.49, 1.98)])
    return cents[int(np.argmax(np.log(each / each.max(1)[:, None] + 1e-3).sum(0)))] / 100


def off_overtones(x, rate, key, most):
    """In semitones, for what is bowed or blown, whose overtones are exact multiples."""
    x = x[int(0.03 * rate):int(1.5 * rate)].mean(1)
    e = np.sqrt(np.convolve(x**2, np.ones(rate // 50) / (rate // 50), 'same'))
    x = x[:np.nonzero(e > e.max() * 0.05)[0][-1] + 1]
    s = np.abs(np.fft.rfft(x * np.hanning(len(x)), 1 << 19))**2
    f = np.fft.rfftfreq(1 << 19, 1 / rate)
    hz = 440 * 2 ** ((key - 69) / 12)
    cents = np.arange(-80, 81, 2)
    # A vibrato is as wide as this, so its middle is found and not its loudest side.
    wide = 2 ** (np.arange(-24, 25, 4) / 1200)
    each = np.array([[np.interp(hz * k * 2 ** (c / 1200) * wide, f, s).mean() for c in cents] for k in range(1, 9) if hz * k < 9000])
    # Strong overtones have more to say, but none decides alone: it may be unsteady. Of all ways tried, repeats of a note agree best with this one.
    top = each.max(1)
    best = cents[int(np.argmax((np.sqrt(top / top.max())[:, None] * np.log(each / top[:, None] + 1e-2)).sum(0)))] / 100
    return best if abs(best) < most else 0.0


def settled(x, rate):
    """The part of a plucked note that tells its pitch: it begins too high and settles, but is soon too faint to count."""
    step = rate // 50
    e = 10 * np.log10(np.array([(x[i:i + step]**2).mean() for i in range(0, min(len(x), 2 * rate) - step, step)]) + 1e-12)
    end = next((i for i in range(int(np.argmax(e)), len(e)) if e[i] < e.max() - 25), len(e)) * step
    end = max(end, int(0.12 * rate))
    return x[int(end * 0.3):end]


def tuning(x, rate, key, name, holds, more, most):
    if more.get('untuned'): return 0.0
    if more.get('drum'): return off_drum(x, rate, key)
    if holds or name.endswith('-short'): return off_overtones(x, rate, key, most)
    return off_tune(settled(x, rate), rate, key, most)


def go_round(x, rate, longest):
    """Finds two places that are alike, and lets the end flow into the beginning. Gives the new sound and the place."""
    m = x.mean(1)
    step, wide = rate // 200, int(0.12 * rate)
    env = np.sqrt(np.convolve(m**2, np.ones(rate // 5) / (rate // 5), 'same'))
    last = min(len(x) - wide - 1, int(longest * rate))
    top = np.median(env[int(0.5 * rate):max(last, int(0.6 * rate))])
    # Not where the player already lets go.
    while last > 2.5 * rate and env[last] < 0.6 * top: last -= step
    first = min(int(1.2 * rate), int(last * 0.35))
    fade = min(int(0.35 * rate), first - 1)
    best = (-9, 0, 0)
    # Quick over thin copies, then exact.
    thin = 4
    for b in range(last, max(first + int(1.5 * rate), last - int(1.2 * rate)), -step * 4):
        y = m[b - wide:b:thin]
        for a in range(first, min(first + int(1.5 * rate), b - int(1.4 * rate)), step * 4):
            z = m[a - wide:a + rate // 50:thin]
            n = len(y)
            c = np.correlate(z, y, 'valid')
            sums = np.concatenate([[0], np.cumsum(z.astype(np.float64)**2)])
            q = c / np.sqrt((sums[n:n + len(c)] - sums[:len(c)]) * (y**2).sum() + 1e-12)
            i = int(np.argmax(q))
            q = q[i] - 0.25 * abs(np.log2(env[b - wide // 2] / env[a - wide // 2] + 1e-9))
            if q > best[0]: best = (q, a + i * thin, b)
    q, a, b = best
    if b == 0: return None
    exact = max(range(a - thin, a + thin + 1), key=lambda k: float(np.dot(m[k - wide:k], m[b - wide:b])))
    a = exact
    alike = float(np.clip(np.dot(m[a - fade:a], m[b - fade:b]) / np.sqrt((m[a - fade:a]**2).sum() * (m[b - fade:b]**2).sum() + 1e-12), 0, 1))
    return a, b, fade, alike


SOFT_TO_STRONG = ['pppp', 'ppp', 'pp', 'quiet', 'p', 'mp', 'medium', 'med', 'mf', 'f', 'loud', 'ff', 'fff', 'ffff']
# What is on the keys of the map that comes with the percussion.
PERCUSSION = {32: 'bass drum, rubbed', 33: 'bass drum, rubbed long', 34: 'bass drum, rubbed deep', 35: 'bass drum, rubbed high', 36: 'bass drum', 37: 'snare, tapped', 38: 'snare', 39: 'snare roll', 40: 'snare without wires',
    41: 'roll without wires', 42: 'gong, scraped', 46: 'gong', 47: 'cymbal swell, short', 48: 'cymbal swell', 49: 'crash cymbals', 50: 'cymbal swell, long', 51: 'hanging cymbal', 53: 'tambourine, shaken', 54: 'tambourine',
    55: 'tambourine roll', 56: 'cowbell', 59: 'hanging cymbal, stick', 60: 'high conga, tapped', 61: 'high conga', 62: 'conga, tapped', 63: 'conga', 64: 'low conga, tapped', 65: 'low conga', 67: 'anvil', 68: 'brake drum',
    69: 'ratchet, one turn', 70: 'ratchet, fast', 71: 'ratchet, slow', 72: 'guiro', 75: 'claves', 76: 'high log drum', 77: 'low log drum', 78: 'triangle, held', 79: 'triangle', 80: 'small triangle, held', 81: 'small triangle',
    82: 'sleigh bells', 83: 'bell tree 1', 84: 'bell tree 2', 85: 'bell tree 3', 86: 'bell tree 4', 88: 'strange metal', 94: 'ringing bar', 101: 'bowed cymbal 1', 102: 'bowed cymbal 2', 103: 'bowed cymbal 3', 104: 'bowed cymbal 4'}


PLAIN = [('bdrum', 'bass drum'), ('tenorh', 'high tenor drum'), (r'tenor(?! drum)', 'tenor drum'), ('susp', 'hanging cymbal'), (r'(hard|soft|wood)mall', r'\1 mallet'), ('nosnare', 'without wires'), ('fing cymb', 'finger cymbals'),
    (r'\basc', 'up '), (r'\bdesc', 'down '), ('gurio', 'guiro'), (r'cymb(?!al)', 'cymbal '), ('rtomtomframe|rtomtom frame', 'frame drum'), ('tubamp', 'tuba mouthpiece '), ('tamb(?!ourine)', 'tambourine '), ('sleighbell', 'sleigh bells '),
    ('glock fx', 'glockenspiel run'), (r'^fx(\d?)', r'bells from Nepal \1'), ('sfx', ''), ('windchimes', 'wind chimes'), ('chaingrind', 'chain grind'), ('timpsnare', 'timp snare'), ('timp', 'kettle drum '), ('ethnic', 'hand drum'), ('slitdrum', 'slit drum '), (r'([a-z])(\d+)$', r'\1 \2'), (' +', ' ')]


def plain(name):
    for a, b in PLAIN: name = re.sub(a, b, name)
    return name.strip()


def on_keys(root, folder, each, only=None):
    """A folder of things without a pitch: each gets a key, by its name. Those that differ only in strength or number share one."""
    things = {}
    for d, _, files in sorted(os.walk(os.path.join(root, folder))):
        for f in sorted(files):
            if not f.lower().endswith('.wav') or only and (d != os.path.join(root, folder) or not re.match(only, f.lower())): continue
            words, strong = [], None
            for w in re.split(r'[_ -]+', re.sub(r'(?<=[a-z])(?=[A-Z][a-z])', '_', f[:-4])):
                w = w.lower()
                m = re.fullmatch(r'([a-z]+)\d*', w)
                if m and m[1] in SOFT_TO_STRONG: strong = SOFT_TO_STRONG.index(m[1])
                elif re.fullmatch(r'v\d', w): strong = int(w[1])
                elif re.fullmatch(r'(rr?|pt)\d+|main|sum|mid', w): pass
                elif not w.isdigit() or each and len(files) > 40: words.append(w)
            # Several of the same, such as shake1 to shake8.
            if words and not each and strong is None and len(re.sub(r'\d+$', '', words[-1])) > 3 and len(words) == 1: words[-1] = re.sub(r'\d+$', '', words[-1])
            things.setdefault(' '.join(words), {}).setdefault(strong, []).append(os.path.join(d, f))
    first = 36 if len(things) <= 90 else max(0, 127 - len(things))
    names = {}
    for key, (name, by) in enumerate(sorted(things.items()), first):
        if key > 127: print('NO KEY LEFT for', name); continue
        names[key] = plain(name)
        l = sorted(by, key=lambda s: -1 if s is None else s)
        for i, s in enumerate(l):
            for p in by[s]: yield dict(path=p, lokey=key, hikey=key, pitch_keycenter=key, lovel=128 * i // len(l), hivel=128 * (i + 1) // len(l) - 1), names


def make(root, one):
    name, title, family, about, tags, where, more = one
    holds, longest, is_kit = more.get('holds', False), more['seconds'], more.get('kit', False)
    names = {}
    if isinstance(where, list): source, names = [(o, low, high) for sfz, low, high in where for o in regions(root, sfz)], PERCUSSION if is_kit else {}
    elif is_kit:
        source = []
        for o, names in on_keys(root, where, more.get('each', False), more.get('only')): source.append((o, 0, 127))
    else: source = [(o, 0, 127) for o in named(root, where, more['levels'])]
    zones, takes, seen, fine, places = [], [], {}, [], set()
    for o, low, high in source:
        a, b = max(int(o['lokey']), low), min(int(o['hikey']), high)
        if a > b: continue
        if o['path'].lower() not in seen:
            x, rate = sf.read(o['path'], dtype='float32', always_2d=True)
            x = x[:, :2]
            e = np.sqrt(np.convolve((x**2).mean(1), np.ones(rate // 200) / (rate // 200), 'same'))
            body = np.sort(e[:rate * 3])[int(min(len(e), rate * 3) * 0.8)]
            begin = max(0, int(np.argmax(e > body * 0.06)) - rate // 200)
            x = x[begin:]
            key = float(o['pitch_keycenter'])
            off = tuning(x, rate, key, name, holds, more, 0.4 if isinstance(where, list) else 0.78) if not is_kit else 0.0
            r = go_round(x, rate, longest) if holds and len(x) > 2.8 * rate else None
            if r: end, y = r[1], x[:r[1]].copy()
            else:
                end = min(int(longest * rate), len(x))
                y = x[:end].copy()
                n = min(rate // 4, end); y[-n:] *= np.linspace(1, 0, n)[:, None]**2
            if holds: held = y[int(0.3 * rate):]
            else:
                # The loudest part, for things that swell have it late.
                top = max(0, int(np.argmax(e[begin:begin + end])) - rate // 10) if is_kit else 0
                held = y[top:top + int(0.6 * rate)]
            gain = 10 ** ((-20 - loudness(held, rate)) / 20)
            # Evenly loud in the file too, so that all are equally well kept. Nothing is lifted out of silence.
            fit = min(gain, 0.9 / np.abs(y).max())
            gain = min(gain, fit * 6)
            seen[o['path'].lower()] = len(takes)
            takes.append(dict(file=true_name(root, o['path']), begin=begin, end=begin + end, **({'back': begin + r[0], 'fade': r[2], 'alike': round(r[3], 3)} if r else {}),
                              fit=round(float(fit), 4), root=round(key + off, 2), gain=round(float(gain / fit), 3)))
            fine.append(abs(off) * 100)
        z = (seen[o['path'].lower()], a, b, int(o.get('lovel', 0)), int(o.get('hivel', 127)))
        if z not in places: places.add(z); zones.append(list(z))
    if more.get('drum'):
        # A drum has one pitch, however it is hit.
        for k in {round(z[1]) for z in zones}:
            of = {z[0] for z in zones if z[1] == k}
            root = round(float(np.median([takes[i]['root'] for i in of])), 2)
            for i in of: takes[i]['root'] = root
    print(f'{name}: {len(takes)} recordings, {sum("back" in x for x in takes)} go round, up to {max(fine):.0f} cents off, keys {min(z[1] for z in zones)}-{max(z[2] for z in zones)}{", " + str(len(names)) + " things" if names else ""}', flush=True)
    keep = {k: more[k] for k in ('fade', 'tone', 'voices') if k in more}
    return dict(name=name, title=title, family=family, about=about, tags=tags + ['unpitched'] * is_kit, level=2.0, **keep, hall=more.get('far') == 'hall', **({'names': {str(k): v for k, v in sorted(names.items())}} if names else {}), takes=takes, zones=zones)


def true_name(root, path):
    """The files name each other without care for capitals, but the archive minds them."""
    at, parts = root, os.path.relpath(path, root).replace('\\', '/').split('/')
    for i, p in enumerate(parts):
        parts[i] = next(x for x in os.listdir(at) if x.lower() == p.lower())
        at = os.path.join(at, parts[i])
    return '/'.join(parts)


SOURCES = [
    dict(name='vsco-2-ce', title='VSCO 2 Community Edition', about='A whole orchestra: strings, winds, brass, harp, pianos, pipe organ, marimba, bells, timpani and hundreds of drums and other percussion, most of them played in several ways',
         link='https://github.com/sgossner/VSCO-2-CE', url='https://codeload.github.com/sgossner/VSCO-2-CE/zip/refs/tags/1.1.0', size=0, kept=0),
    dict(name='vcsl', title='Versilian Community Sample Library', about='Rarer instruments: ocarinas, recorders, saxophone, harmonica, harpsichord, kalimba, dan tranh, psaltery and strumstick',
         link='https://github.com/sgossner/VCSL', url='https://codeload.github.com/sgossner/VCSL/zip/7f9e4b50cf48d03092cbcb8091c77bc67cd81409', size=0, kept=0),
]


def main(roots, only):
    with Pool(3) as pool:
        for i, (s, table) in enumerate(zip(SOURCES, (VSCO, VCSL))):
            to = os.path.join(HERE, 'sources', s['name'] + '.json')
            old = json.load(open(to, encoding='utf8')) if os.path.exists(to) else dict(instruments=[])
            # Bytes of the archive, and of what Kanade makes of it.
            s.update({k: old.get(k, 0) for k in ('size', 'kept')})
            kept = {m['name']: m for m in old['instruments'] if only and m['name'] not in only}
            new = {m['name']: m for m in pool.starmap(make, [(roots[i], x) for x in table if x[0] not in kept], 1)}
            # How loud they are was measured with the test of the library.
            levels = {m['name']: m['level'] for m in old['instruments'] if 'level' in m}
            made = [{**m, 'level': levels.get(m['name'], m['level'])} for m in ({**kept, **new}[x[0]] for x in table)]
            # What the files must be, so that nothing else is ever used.
            sums = {f: hashlib.sha256(open(os.path.join(roots[i], f), 'rb').read()).hexdigest() for f in sorted({x['file'] for m in made for x in m['takes']})}
            line = lambda x: json.dumps(x, separators=(',', ':'))
            with open(to, 'w', encoding='utf8', newline='\n') as w:
                w.write(line({**s, 'maker': 'Versilian Studios', 'licence': 'CC0 1.0'})[:-1] + ',\n"files":{\n' + ',\n'.join(f'{line(f)}:"{h}"' for f, h in sums.items()) + '},\n"instruments":[\n')
                w.write(',\n'.join(line({k: v for k, v in m.items() if k not in ('takes', 'zones')})[:-1] + ',"takes":[\n' + ',\n'.join(map(line, m['takes'])) + '],\n"zones":' + line(m['zones']) + '}' for m in made) + ']}\n')


if __name__ == '__main__': main(sys.argv[1:3], sys.argv[3:])
