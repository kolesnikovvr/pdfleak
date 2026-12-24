"""Compares the app's checking process with the command-line program, byte for byte.
Usage: python tests/same_as_cli.py <pdfleak.exe> <scratch folder> <folder with PDFs>..."""
import json, os, pathlib, random, struct, subprocess, sys

APP = pathlib.Path(__file__).resolve().parent.parent / "out" / "program" / "pdfleak-app.exe"
cli, scratch, folders = pathlib.Path(sys.argv[1]).resolve(), pathlib.Path(sys.argv[2]), sys.argv[3:]


def app(path):
    with open(path, "rb") as file:
        done = subprocess.run([APP, "--check-standard-input"], stdin=file, stdout=subprocess.PIPE,
                              env=dict(os.environ, PDFLEAK_REPORT_NAME=path.name), timeout=150)
    data, parts = done.stdout, []
    if done.returncode or data[:8] != b"pdfleak1":
        return None
    at = 8
    while at < len(data):
        size = struct.unpack_from("<Q", data, at)[0]
        parts.append(data[at + 8:at + 8 + size])
        at += 8 + size
    return parts


def same(path):
    run = lambda *a: subprocess.run([cli, *a, path.name], cwd=path.parent, capture_output=True, timeout=150)
    text, js, parts = run(), run("--json"), app(path)
    if parts is None:
        return "the app has no answer; command line: exit code %d" % text.returncode
    if parts[1] != text.stdout or parts[2] != js.stdout:
        return "different"
    view, full = json.loads(parts[0]), json.loads(js.stdout)
    ok = (view["found"], view["pages"], len(view["not_checked"])) == (len(full["findings"]), full["pages"], len(full["not_checked"]))
    return None if ok else "the view disagrees"


damaged = scratch / "damaged"
damaged.mkdir(exist_ok=True)
rng = random.Random(7)
sources = [p for p in sorted(pathlib.Path(folders[0]).rglob("*.pdf"))]
for source in sources:
    data = source.read_bytes()
    (damaged / f"cut-{source.name}").write_bytes(data[:len(data) * 2 // 3])
    changed = bytearray(data)
    for _ in range(12):
        changed[rng.randrange(len(data))] = rng.randrange(256)
    (damaged / f"changed-{source.name}").write_bytes(changed)
(damaged / "empty.pdf").write_bytes(b"")
(damaged / "noise.pdf").write_bytes(rng.randbytes(50_000))

for folder in [*folders, damaged]:
    files = sorted(pathlib.Path(folder).rglob("*.pdf"))
    bad = [(f.name, w) for f in files if (w := same(f))]
    print(f"{folder}: {len(files) - len(bad)} of {len(files)} identical")
    for line in bad:
        print("  ", *line)
