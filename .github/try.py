"""Starts a freshly built Kanade: an assistant writes and exports a small song, then the window opens and is pictured.
python try.py <kanade> <folder for what it makes> [formats, such as wav,flac,ogg,mp3]"""
import array, json, os, pathlib, subprocess, sys, threading, time, wave

kanade, out = pathlib.Path(sys.argv[1]).resolve(), pathlib.Path(sys.argv[2]).resolve()
formats = (sys.argv[3] if len(sys.argv) > 3 else "wav,flac,ogg,mp3,m4a").split(",")
out.mkdir(parents=True, exist_ok=True)
# A home of its own; no sound card, no internet, no other assistants.
env = dict(os.environ, KANADE_HOME=str(out / "home"), KANADE_CHANNEL=f"kanade-try-{os.getpid()}", KANADE_SILENT="1", KANADE_OFFLINE="1", KANADE_ASSISTANTS="none")


started = []


def crash():
    f = out / "home" / "last-crash.txt"
    return f.read_text(encoding="utf-8", errors="replace")[:4000] if f.exists() else ""


def give_up(why):
    print(f"FAILED: {why}\n{crash()}", flush=True)
    for p in started:
        p.kill()
    os._exit(1)


# Nothing here may hang.
clock = threading.Timer(240, give_up, ["it took longer than 4 minutes"])
clock.daemon = True
clock.start()

serve = subprocess.Popen([kanade, "serve"], env=env)
started.append(serve)
try:
    time.sleep(2)
    if serve.poll() is not None:
        give_up(f"`kanade serve` ended with {serve.returncode}")
    mcp = subprocess.Popen([kanade, "mcp", "--no-window"], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, encoding="utf-8")

    def say(**message):
        mcp.stdin.write(json.dumps({"jsonrpc": "2.0", **message}) + "\n")
        mcp.stdin.flush()

    def ask(method, params, n=[0]):
        n[0] += 1
        say(id=n[0], method=method, params=params)
        for line in mcp.stdout:
            answer = json.loads(line)
            if answer.get("id") == n[0]:
                return answer.get("result") or give_up(f"{method}: {line}")
        give_up(f"{method}: the connection was closed")

    def tool(called, **arguments):
        r = ask("tools/call", {"name": called, "arguments": arguments})
        text = r["content"][0]["text"]
        if r.get("isError"):
            give_up(f"{called}: {text}")
        return text

    hello = ask("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "Try", "version": "1"}})
    say(method="notifications/initialized")
    print(hello["serverInfo"], len(ask("tools/list", {})["tools"]), "tools", flush=True)
    made = tool("song_create", name="Try", bpm=120)
    song = {"song": int(made.split()[1])}
    tool("track_add", **song, name="Bass", kind="synth")
    tool("track_add", **song, name="Tune", kind="synth")
    tool("pattern_write", **song, parts=[{"pattern": "A", "track": "Bass", "melody": "A2:4 E2:4"}, {"pattern": "B", "track": "Tune", "melody": "A4:2 C5:2 E5:4"}])
    for f in formats:
        path = out / f"try.{f}"
        tool("export", **song, path=str(path))
        if not path.exists() or path.stat().st_size < 5000:
            give_up(f"{path.name} is missing or nearly empty")
        print(path.name, path.stat().st_size, "bytes", flush=True)
    tool("song_save", **song, path=str(out / "Try.kanade"))
    mcp.stdin.close()
    mcp.wait(20)
finally:
    serve.kill()
    serve.wait()

# One that was killed must not keep the next from letting assistants in.
again = subprocess.Popen([kanade, "serve"], env=env)
started.append(again)
time.sleep(3)
if again.poll() is not None:
    give_up("after a Kanade was killed, the next one cannot start")
again.kill()
again.wait()
print("starts again after it was killed", flush=True)

if "wav" in formats:
    with wave.open(str(out / "try.wav")) as w:
        width, data = w.getsampwidth(), w.readframes(w.getnframes())
    # The two highest bytes of each sample are enough to tell sound from silence.
    top = bytearray(len(data) // width * 2)
    top[0::2], top[1::2] = data[width - 2::width], data[width - 1::width]
    loudest = max(map(abs, array.array("h", top))) / 32768
    print(f"loudest sample {loudest:.3f}", flush=True)
    if not 0.01 < loudest <= 1:
        give_up("the exported song is silent")

picture = out / "window.png"
window = subprocess.run([kanade, out / "Try.kanade"], env=dict(env, KANADE_SHOT=str(picture), KANADE_TAB="roll,track1"), timeout=150)
if window.returncode or not picture.exists() or picture.stat().st_size < 20000:
    give_up(f"the window: exit code {window.returncode}, picture {picture.stat().st_size if picture.exists() else 'missing'}")
print("window pictured,", picture.stat().st_size, "bytes", flush=True)
if crash():
    give_up("something crashed on the way")
print("Kanade works", flush=True)
