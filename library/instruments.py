"""What the free collections hold, as instruments. Read by make_recipes.py."""

# name: title, family, what is said about it, tags, where the recordings are, and more:
#   seconds   the most of each recording        holds   can it be held, or does it die away by itself
#   fade      seconds it rings after its note   far     how large the room is: near or hall
#   tone      how bright it starts out          kit     every key is another thing without a pitch
#   untuned   its overtones hide its pitch from the tuner, so it is trusted as it is
#   drum      its overtones are not multiples, so only the lowest tells its pitch
#   only      which files of the folder, and none of those in folders below it
#   levels    parts of file names, from soft to strong, where no map says so
S, W, B, K, P = 'Strings', 'Winds', 'Brass', 'Keys', 'Percussion'


def bowed(name, title, what, tags, sfz, far='near', keys=(0, 127), more=()):
    """The four ways a stringed instrument is played."""
    one = lambda end: [(sfz + end, *keys)]
    yield name, title, S, what, tags, one('SusVB' if sfz == 'Contrabass' else 'Vib' if sfz == 'SViolin' else 'SusVib'), dict(holds=True, seconds=6.5, fade=0.3, far=far)
    yield from more
    yield name + '-short', title + ', short', S, 'Short, driving strokes of the bow', ['orchestra', 'battle', 'rhythm'], one('Spic'), dict(seconds=1.5, fade=0.5, far=far)
    yield name + '-plucked', title + ', plucked', S, 'Plucked with the finger', ['funny', 'sneaking', 'rhythm'], one('Pizz'), dict(seconds=2.5, fade=0.6, far=far)
    yield name + '-trembling', title + ', trembling', S, 'The bow shakes quickly: something is about to happen', ['tension', 'danger', 'chords'], one('Trem'), dict(holds=True, seconds=5, fade=0.35, far=far)


def section(end):
    return [('Contrabass' + ('SusVB' if end == 'SusVib' else end), 0, 35), ('CelloEns' + end, 36, 54), ('ViolaEns' + end, 55, 64), ('ViolinEns' + end, 65, 127)]


held = lambda **x: dict(holds=True, seconds=6, fade=0.25, **x)
short = dict(seconds=1.5, fade=0.4)
kit = dict(kit=True, fade=4, tone=3, seconds=12)
VSCO = [
    *bowed('violin', 'Solo violin', 'One violin with its own vibrato', ['melody', 'sad', 'love', 'orchestra'], 'SViolin'),
    *bowed('violins', 'Violins', 'Many violins together', ['orchestra', 'melody', 'love', 'grand'], 'ViolinEns', 'hall'),
    *bowed('violas', 'Violas', 'Several violas together, between violins and cellos', ['orchestra', 'calm', 'sad', 'chords'], 'ViolaEns', 'hall'),
    *bowed('cellos', 'Cellos', 'Several cellos together, dark and warm', ['melody', 'sad', 'calm', 'orchestra'], 'CelloEns', 'hall'),
    *bowed('double-bass', 'Double bass', 'One double bass, the floor of an orchestra', ['orchestra', 'dark', 'calm'], 'Contrabass', more=[
        ('double-bass-plain', 'Double bass, plain', S, 'Bowed without vibrato, still and cold', ['orchestra', 'dark', 'tension'], [('ContrabassSusNV', 0, 127)], dict(holds=True, seconds=6.5, fade=0.3))]),
    ('strings', 'String orchestra', S, 'Basses, cellos, violas and violins over the whole keyboard', ['orchestra', 'grand', 'chords', 'melody'], section('SusVib'), dict(holds=True, seconds=6.5, fade=0.4, far='hall')),
    ('strings-short', 'String orchestra, short', S, 'Short, driving strokes over the whole keyboard', ['orchestra', 'battle', 'rhythm'], section('Spic'), dict(seconds=1.5, fade=0.5, far='hall')),
    ('strings-plucked', 'String orchestra, plucked', S, 'Pizzicato over the whole keyboard', ['funny', 'sneaking', 'orchestra', 'rhythm'], section('Pizz'), dict(seconds=2.5, fade=0.6, far='hall')),
    ('strings-trembling', 'String orchestra, trembling', S, 'All bows shake: something is about to happen', ['orchestra', 'tension', 'danger', 'chords'], section('Trem'), dict(holds=True, seconds=5, fade=0.4, far='hall')),
    ('harp', 'Harp', S, 'Its strings ring into each other', ['magic', 'calm', 'melody', 'chords'], [('Harp', 0, 127)], dict(seconds=6, fade=1.8, voices=24)),

    ('flute', 'Flute', W, 'With its own vibrato', ['orchestra', 'happy', 'melody'], [('FluteSusVib', 0, 127)], held()),
    ('flute-plain', 'Flute, plain', W, 'Without vibrato. Write your own, or keep it calm', ['orchestra', 'calm', 'melody'], [('FluteSusNV', 0, 127)], held()),
    ('flute-swelling', 'Flute, swelling', W, 'Each note grows and begins to waver', ['orchestra', 'love', 'melody'], [('FluteExpVib', 0, 127)], held()),
    ('flute-short', 'Flute, short', W, 'Short notes', ['orchestra', 'lively', 'rhythm'], [('FluteStac', 0, 127)], short),
    ('piccolo', 'Piccolo', W, 'The smallest flute, high above all others', ['orchestra', 'happy', 'melody', 'triumph'], [('PiccoloSus', 0, 127)], held()),
    ('piccolo-short', 'Piccolo, short', W, 'Short notes', ['orchestra', 'happy', 'rhythm'], [('PiccoloStac', 0, 127)], short),
    ('oboe', 'Oboe', W, 'Narrow and longing, with its own vibrato', ['orchestra', 'sad', 'melody'], [('OboeSusVib', 0, 127)], held()),
    ('oboe-plain', 'Oboe, plain', W, 'Without vibrato', ['orchestra', 'sad', 'melody'], [('OboeSusNV', 0, 127)], held()),
    ('oboe-short', 'Oboe, short', W, 'Short notes', ['orchestra', 'funny', 'rhythm'], [('OboeStac', 0, 127)], short),
    ('clarinet', 'Clarinet', W, 'Round and hollow, dark below and bright above', ['orchestra', 'melody', 'night'], [('ClarinetSus', 0, 127)], held()),
    ('clarinet-short', 'Clarinet, short', W, 'Short notes', ['orchestra', 'funny', 'rhythm'], [('ClarinetStac', 0, 127)], short),
    ('bassoon', 'Bassoon', W, 'Dry and a little comical, or sad when it is high', ['orchestra', 'funny', 'melody'], [('BassoonSus', 0, 127)], held()),
    ('bassoon-vibrato', 'Bassoon, wavering', W, 'With vibrato', ['orchestra', 'sad', 'melody'], [('BassoonVib', 0, 127)], held()),
    ('bassoon-short', 'Bassoon, short', W, 'Short notes, as when somebody sneaks', ['orchestra', 'funny', 'sneaking', 'rhythm'], [('BassoonStac', 0, 127)], short),

    ('horn', 'French horn', B, 'Noble and warm', ['orchestra', 'grand', 'melody', 'mountains'], [('FHornSus', 0, 127)], held()),
    ('horn-muted', 'French horn, muted', B, 'With the hand or a mute in the bell: far away, or menacing', ['orchestra', 'tension', 'night'], [('FHornMute', 0, 127)], held()),
    ('horn-short', 'French horn, short', B, 'Short notes', ['orchestra', 'battle', 'rhythm'], [('FHornStac', 0, 127)], short),
    ('trumpet', 'Trumpet', B, 'Bright and proud', ['orchestra', 'triumph', 'battle', 'melody'], [('TrumpetSus', 0, 127)], held()),
    ('trumpet-vibrato', 'Trumpet, wavering', B, 'With vibrato, for songs', ['love', 'city', 'melody'], [('TrumpetSusVib', 0, 127)], held()),
    ('trumpet-muted', 'Trumpet, muted', B, 'With a straight mute: thin, sharp and far', ['orchestra', 'tension', 'funny'], [('TrumpetStraightMuteSus', 0, 127)], held()),
    ('trumpet-harmon', 'Trumpet, night mute', B, 'With a harmon mute: a small, lonely buzz, as in old jazz', ['night', 'city', 'lonely', 'melody'], [('TrumpetHarmonMuteSus', 0, 127)], held()),
    ('trumpet-short', 'Trumpet, short', B, 'Short notes, for signals', ['orchestra', 'battle', 'triumph', 'rhythm'], [('TrumpetStac', 0, 127)], short),
    ('trombone', 'Trombone', B, 'Broad and strong', ['orchestra', 'grand', 'battle', 'melody'], [('TromboneSus', 0, 127)], held()),
    ('trombone-vibrato', 'Trombone, wavering', B, 'With vibrato', ['orchestra', 'love', 'melody'], [('TromboneVib', 0, 127)], held()),
    ('trombone-short', 'Trombone, short', B, 'Short notes', ['orchestra', 'battle', 'rhythm'], [('TromboneStac', 0, 127)], short),
    ('tuba', 'Tuba', B, 'The deepest brass', ['orchestra', 'dark', 'funny', 'monster'], [('TubaSus', 0, 127)], held()),
    ('tuba-short', 'Tuba, short', B, 'Short notes', ['orchestra', 'funny', 'rhythm'], [('TubaStac', 0, 127)], short),
    ('old-trombone', 'Bass trombone', B, 'Another trombone, deeper and rougher', ['orchestra', 'dark', 'battle', 'monster'], 'Brass/OldTrombone/Sustain', held(levels=['_v1_', '_v2_', '_v3_', '_v4_', '_v5_'])),
    ('old-trombone-vibrato', 'Bass trombone, wavering', B, 'With vibrato', ['dark', 'melody'], 'Brass/OldTrombone/Vibrato', held(levels=[''])),
    ('old-trombone-short', 'Bass trombone, short', B, 'Short notes', ['dark', 'battle', 'rhythm'], 'Brass/OldTrombone/Short', dict(levels=['_v1_', '_v2_', '_v3_'], **short)),
    ('old-trombone-buzz', 'Bass trombone, buzzing', B, 'Rattling and ugly, for monsters', ['monster', 'danger', 'dark'], 'Brass/OldTrombone/Buzz', held(levels=['_v1_', '_v2_'])),
    ('old-trombone-fall', 'Bass trombone, falling', B, 'Each note slides down at its end: something went wrong', ['funny', 'monster'], 'Brass/OldTrombone/Fall', dict(levels=[''], seconds=5, fade=1.5)),

    ('piano', 'Upright piano', K, 'Close and a little old', ['calm', 'melody', 'chords', 'village'], [('UprightPiano', 0, 127)], dict(seconds=8, fade=0.35, voices=24)),
    ('piano-second', 'Second upright piano', K, 'Another upright piano, in another room', ['old', 'melody', 'chords', 'village'], [('VSUpright1', 0, 127)], dict(seconds=8, fade=0.35, voices=24)),
    ('organ', 'Pipe organ, full', K, 'An organ with many pipes sounding', ['castle', 'grand', 'chords', 'old'], [('OrganLoud', 0, 127)], held(voices=24, far='hall')),
    ('organ-soft', 'Pipe organ, soft', K, 'An organ with few and gentle pipes', ['calm', 'sad', 'chords', 'old'], [('OrganQuiet', 0, 127)], held(voices=24, far='hall')),
    ('organ-pedal', 'Pipe organ pedal, full', K, 'The deep pipes that are played with the feet', ['castle', 'grand', 'dark'], [('OrganLoudPedal', 0, 127)], held(far='hall')),
    ('organ-pedal-soft', 'Pipe organ pedal, soft', K, 'The deep pipes, gently', ['calm', 'dark', 'old'], [('OrganQuietPedal', 0, 127)], held(far='hall')),

    ('marimba', 'Marimba', P, 'Bars of wood over tubes, warm and short', ['calm', 'happy', 'melody', 'rhythm'], [('Marimba', 0, 127)], dict(seconds=4, fade=1.2, tone=2)),
    ('xylophone', 'Xylophone', P, 'Bars of hard wood: dry, bright and funny', ['funny', 'happy', 'melody', 'rhythm'], [('Xylophone', 0, 127)], dict(seconds=3, fade=1, tone=3)),
    ('glockenspiel', 'Glockenspiel', P, 'Small bars of steel, sparkling', ['magic', 'childhood', 'happy', 'melody'], [('Glockenspiel', 0, 127)], dict(seconds=7, fade=2, tone=3)),
    ('chimes', 'Orchestral chimes', P, 'Long hanging tubes, struck like the bells of a church', ['castle', 'grand', 'triumph'], [('TubularBells', 0, 127)], dict(seconds=9, fade=2, tone=3, untuned=True, far='hall')),
    ('timpani', 'Timpani', P, 'Large kettle drums with a pitch', ['orchestra', 'battle', 'grand', 'rhythm'], [('Timpani', 0, 127)], dict(seconds=5, fade=2, tone=2, drum=True, far='hall')),
    ('timpani-roll', 'Timpani, rolling', P, 'Kettle drums in quick strokes, for as long as the note is held', ['orchestra', 'tension', 'danger', 'grand'], [('TimpaniRolls', 0, 127)], dict(holds=True, seconds=6, fade=0.6, tone=2, drum=True, far='hall')),
    ('percussion', 'Orchestral percussion', P, 'Bass drum, snare, cymbals, gong, tambourine, congas, triangle, anvil and more, one on each key', ['orchestra', 'rhythm', 'battle', 'grand'], [('GM-StylePerc', 0, 127)], dict(kit, seconds=17)),
    ('percussion-more', 'Orchestral percussion, more', P, 'Further strokes: guiro, triangles, a hanging cymbal struck on its bell and scraped', ['orchestra', 'rhythm'], 'Percussion', dict(kit, only=r'guiro-(fast|m|slow)_|triangle\d-(hitm_|roll)|cymbal-crashshort|suscymb1-(hit-bell|scrape)')),
    ('drums', 'More drums', P, 'Bass drums, four snares, tenor drums, bongos and large hand drums', ['rhythm', 'battle', 'village'], 'VSCO 1 Percussion/drums', kit),
    ('metals', 'Cymbals, gongs and metals', P, 'Cymbals, gongs, triangles, bells, wind chimes, brake drum, flexatone', ['tension', 'magic', 'rhythm'], 'VSCO 1 Percussion/varMetal', dict(kit, seconds=17)),
    ('woods', 'Woods and shakers', P, 'Claves, guiro, maracas, slapstick, vibraslap, wood blocks, slit drums', ['rhythm', 'village', 'funny'], 'VSCO 1 Percussion/varWood', kit),
    ('oddities', 'Oddities', P, 'Bubbles, breaking glass, zaps, scrapes and other finds', ['magic', 'funny', 'machine'], 'Miscellania Raw/Misc 1', dict(kit, each=True)),
    ('oddities-more', 'Bells and glissandos', P, 'Bells from Nepal, runs over a glockenspiel, sleigh bells, tambourines', ['magic', 'winter', 'happy'], 'Miscellania Raw/Misc 2', dict(kit, each=True)),
]

EDGE, ZITHER = 'Aerophones/Edge-blown Aerophones/', 'Chordophones/Zithers/'
one = ['']
VCSL = [
    ('ocarina', 'Ocarina', W, 'A flute of clay, round and warm', ['village', 'childhood', 'melody', 'calm'], EDGE + 'Ocarina, Typical/Sustains/SusVib', held(levels=one)),
    ('ocarina-small', 'Small ocarina', W, 'A higher ocarina, clear as a bird', ['village', 'childhood', 'melody', 'happy'], EDGE + 'Ocarina, Small/Sustain', held(levels=one)),
    ('recorder-soprano', 'Soprano recorder', W, 'A wooden flute, high and cheerful', ['old', 'village', 'castle', 'melody', 'happy'], EDGE + 'Baroque Soprano Recorder/Sustain', held(levels=one)),
    ('recorder-alto', 'Alto recorder', W, 'A wooden flute, soft and plain', ['old', 'village', 'castle', 'melody'], EDGE + 'Baroque Alto Recorder/SusVib', held(levels=one)),
    ('recorder-tenor', 'Tenor recorder', W, 'A wooden flute, low and gentle', ['old', 'calm', 'castle', 'melody'], EDGE + 'Baroque Tenor Recorder/SusVib', held(levels=one)),
    ('recorder-bass', 'Bass recorder', W, 'The lowest wooden flute, breathy and dark', ['old', 'calm', 'night', 'melody'], EDGE + 'Baroque Bass Recorder/SusVib', held(levels=one)),
    ('saxophone', 'Tenor saxophone', W, 'With its own vibrato', ['night', 'city', 'melody', 'love'], 'Aerophones/Reed Aerophones/Tenor Saxophone/Vibrato', held(levels=one)),
    ('harmonica', 'Harmonica', W, 'A mouth organ, for long roads and campfires', ['travel', 'desert', 'lonely', 'melody'], 'Aerophones/Free Aerophones/Harmonica-Hohner-Special20-C/Sustains/Vib', dict(holds=True, seconds=5, fade=0.25, levels=one)),
    ('psaltery-bowed', 'Bowed psaltery', S, 'A small old zither, stroked with a bow: thin, silvery and a little strange', ['old', 'magic', 'melody', 'sad', 'castle'], ZITHER + 'Psaltery, Bowed and Plucked/LongBow', dict(holds=True, seconds=6, fade=0.6, levels=one)),
    ('psaltery', 'Psaltery', S, 'Many thin strings over a small board, plucked', ['old', 'magic', 'melody', 'castle'], ZITHER + 'Psaltery, Bowed and Plucked/Pluck', dict(seconds=6, fade=1.5, levels=one)),
    ('dan-tranh', 'Dan tranh', S, 'A zither from Vietnam, a close relative of the koto and the guzheng', ['asian', 'calm', 'melody', 'old'], ZITHER + 'Dan Tranh/Normal', dict(seconds=5, fade=1.2, levels=['_mf_', '_f_', '_ff_'])),
    ('strumstick', 'Strumstick', S, 'Three steel strings on a long stick, close to a dulcimer: bright and rustic', ['village', 'travel', 'happy', 'melody'], 'Chordophones/Composite Chordophones/Strumstick/Finger', dict(seconds=5, fade=0.5, levels=['_vl1_', '_vl2_', '_vl3_'])),
    ('harpsichord', 'Harpsichord', K, 'Its strings are plucked by quills', ['old', 'lively', 'chords', 'castle'], ZITHER + 'Harpsichord, French/Sustains', dict(seconds=6, fade=0.2, voices=24, levels=one)),
    ('kalimba', 'Kalimba', P, 'Metal tongues over a wooden board, played with the thumbs', ['village', 'happy', 'calm', 'melody'], 'Idiophones/Plucked Idiophones/Kalimba, Kenya', dict(seconds=4, fade=1, levels=one)),
]
