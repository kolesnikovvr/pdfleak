"""Builds pdfleak for Windows and packs the unsigned Microsoft Store package (MSIX).

  python build.py                                  test package with placeholder identity
  python build.py --name NAME --publisher "CN=..." --display-name "..."   the real package

Needs Python 3.11 or newer, Rust and the Windows SDK. Everything is written to out/ next to this
file; --dist puts the package somewhere else. The build stops if a private path would be shipped,
or if the licence of something that is compiled in is not known.
"""
import argparse
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile
from xml.sax.saxutils import escape

import prepare_web

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent
SHELL = HERE / "shell"
PROGRAM = HERE / "out" / "program"
NOTICES = ["THIRD-PARTY-NOTICES.txt", "RUST-LIBRARY-LICENSES.html"]
HOLDERS = {"name": "PLACEHOLDER.pdfleak", "publisher": "CN=PLACEHOLDER", "display_name": "PLACEHOLDER"}


def sdk(tool):
    kits = pathlib.Path(r"C:\Program Files (x86)\Windows Kits\10\bin")
    found = sorted(kits.glob(f"10.*/x64/{tool}"), key=lambda p: [int(n) for n in p.parts[-3].split(".")])
    if not found:
        sys.exit(f"{tool} not found: the Windows SDK is not installed")
    return found[-1]


def run(*command, **kw):
    done = subprocess.run([str(c) for c in command], capture_output=True, encoding="utf-8", errors="replace", **kw)
    if done.returncode:
        sys.exit(f"{pathlib.Path(str(command[0])).name} failed:\n{done.stdout}\n{done.stderr}")
    return done.stdout


def settings():
    env = dict(os.environ, RC=str(sdk("rc.exe")))
    target = pathlib.Path(env.setdefault("CARGO_TARGET_DIR", str(HERE / "out" / "target"))).resolve()
    cargo = pathlib.Path(env.get("CARGO_HOME", pathlib.Path.home() / ".cargo")).resolve()
    # Error messages contain source paths. The last rule that fits is used, so the longest come last.
    hidden = {pathlib.Path.home(): "home", cargo: "cargo", ROOT: "pdfleak", target: "target"}
    rules = [f"--remap-path-prefix={path}={name}" for path, name in sorted(hidden.items(), key=lambda i: len(str(i[0])))]
    env.pop("RUSTFLAGS", None)
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(rules)
    return env, target, cargo


def compile_program():
    env, target, cargo = settings()
    print("compiling...")
    run("cargo", "build", "--release", "--locked", cwd=SHELL, env=env)
    PROGRAM.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(target / "release" / "pdfleak-app.exe", PROGRAM / "pdfleak-app.exe")
    version = re.search(r'name = "webview2-com-sys"\nversion = "([^"]+)"', (SHELL / "Cargo.lock").read_text("utf-8")).group(1)
    loader = next(cargo.glob(f"registry/src/*/webview2-com-sys-{version}/x64/WebView2Loader.dll"))
    shutil.copyfile(loader, PROGRAM / "WebView2Loader.dll")


# ---------- licences ----------

# How to recognise the text of a licence. If there is a choice, the first one with a text is used.
KNOWN = {
    "MIT": "permission is hereby granted, free of charge",
    "BSD-3-Clause": "neither the name",
    "Zlib": "this software is provided 'as-is'",
    "Unicode-3.0": "unicode license v3",
    "Apache-2.0": "apache license",
}
# Published from one repository, but only the second package has the licence text.
SAME_SOURCE = {"alloc-stdlib": "alloc-no-stdlib"}


def needed(expression):
    """[[A, B], [C]] for "(A OR B) AND C". Anything unexpected stops the build."""
    chosen = []
    for part in re.split(r"\s+AND\s+", expression.replace("/", " OR ")):
        names = re.split(r"\s+OR\s+", part.strip().strip("()"))
        fits = [name for name in KNOWN if name in names]
        if not fits or any(re.search(r"[()]|\bWITH\b", name) for name in names):
            sys.exit(f"unknown licence: {expression}")
        chosen.append(fits)
    return chosen


def files_with_licences(package):
    named = re.compile(r"(?i)(licen[sc]e|copying|copyright|notice|unlicense)")
    folder = pathlib.Path(package["manifest_path"]).parent
    return [f.read_text("utf-8", "replace").strip() for f in sorted(folder.iterdir()) if f.is_file() and named.match(f.name)]


def licence_texts(package, others, env):
    texts = files_with_licences(package)
    if not texts and package["name"] in SAME_SOURCE:
        texts = files_with_licences(next(p for p in others if p["name"] == SAME_SOURCE[package["name"]]))
    own = []
    for choice in needed(package["license"] or "none"):
        found = [[t for t in texts if KNOWN[name] in " ".join(t.lower().split())] for name in choice]
        fitting = next((f for f in found if f), None)
        if not fitting:
            # Some packages name the MIT licence without its text. The standard text comes with Rust.
            if "MIT" not in choice:
                sys.exit(f"{package['name']} has no text of its licence {choice}")
            text = (rust_docs(env) / "licenses" / "MIT.txt").read_text("utf-8")
            fitting = [f"The package has no copy of the MIT licence. Authors: {', '.join(package['authors']) or 'see ' + str(package['repository'])}\n\n{text.strip()}"]
        own += [t for t in fitting if t not in own]
    return "\n\n".join(own)


def rust_docs(env):
    return pathlib.Path(run("rustc", "--print", "sysroot", env=env).strip()) / "share" / "doc" / "rust"


def write_notices():
    env, *_ = settings()
    host = re.search(r"host: (\S+)", run("rustc", "-vV", env=env)).group(1)
    listed = json.loads(run("cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", host, cwd=SHELL, env=env))
    tree = run("cargo", "tree", "--locked", "--edges", "normal", "--prefix", "none", "--format", "{p}", cwd=SHELL, env=env)
    used = {tuple(line.split()[:2]) for line in tree.splitlines() if line}
    texts = {}
    for package in listed["packages"]:
        if (package["name"], "v" + package["version"]) in used and package["source"]:
            name = f'{package["name"]} {package["version"]} ({package["license"]})'
            texts.setdefault(licence_texts(package, listed["packages"], env), []).append(name)
    ours = {p["name"] for p in listed["packages"] if not p["source"]}
    if len(used) != sum(map(len, texts.values())) + len(ours):
        sys.exit("some packages have no licence entry")
    parts = [
        "pdfleak is licensed under AGPL-3.0-only (see LICENSE.txt).\nSource: https://github.com/kolesnikovvr/pdfleak\n\n"
        "This program also contains the following components.",
        "Microsoft Edge WebView2 Loader (WebView2Loader.dll)\n\n" + (HERE / "msix/licenses/WebView2Loader.txt").read_text("utf-8").strip(),
        "The Rust standard library\n\nCopyright (c) The Rust Project Developers and others. Its licences and those of its parts are\n"
        "in RUST-LIBRARY-LICENSES.html.",
    ]
    if host.endswith("-gnu"):
        docs = rust_docs(env) / "licenses"
        parts += [
            "The mingw-w64 C runtime\n\n" + (HERE / "msix/licenses/mingw-w64-runtime.txt").read_text("utf-8").strip(),
            "winpthreads, a part of mingw-w64\n\n" + (HERE / "msix/licenses/winpthreads.txt").read_text("utf-8").strip(),
            "libgcc, a part of GCC\n\nCopyright (C) Free Software Foundation, Inc. GPL-3.0-or-later with this exception:\n\n"
            + (docs / "GCC-exception-3.1.txt").read_text("utf-8").strip(),
        ]
    elif not host.endswith("-msvc"):
        sys.exit(f"the licences of the runtime for {host} are not known")
    parts += ["\n".join(names) + "\n\n" + text for text, names in sorted(texts.items(), key=lambda t: t[1])]
    (PROGRAM / NOTICES[0]).write_text(("\n\n" + "=" * 72 + "\n\n").join(parts) + "\n", "utf-8")
    shutil.copyfile(rust_docs(env) / "COPYRIGHT-library.html", PROGRAM / NOTICES[1])


# ---------- private paths ----------

def refuse_private(name, data):
    """Stops if this computer's paths are in a file that is to be shipped."""
    folded = data.lower().replace(b"\\\\", b"\\").replace(b"/", b"\\")
    secrets = {str(ROOT), str(pathlib.Path.home()), *(str(p) for p in ROOT.parents if len(p.parts) > 2)}
    for secret in secrets:
        for coding in ("utf-8", "utf-16-le"):
            if secret.lower().encode(coding) in folded:
                sys.exit(f"{name} contains a private path")
    # The variable LOCALAPPDATA is in the program on purpose, in capitals.
    if any("AppData".encode(coding) in data for coding in ("utf-8", "utf-16-le")):
        sys.exit(f"{name} contains a path with AppData")


def check_package(path):
    refuse_private(path.name, path.read_bytes())
    with zipfile.ZipFile(path) as package:
        for name in package.namelist():
            refuse_private(f"{path.name}: {name}", package.read(name))


# ---------- the package ----------

def pack_msix(args):
    real = args.name is not None
    values = {key: getattr(args, key) if real else holder for key, holder in HOLDERS.items()}
    manifest = (HERE / "msix" / "AppxManifest.template.xml").read_text("utf-8")
    manifest = re.sub(r"<!--.*?-->\n?", "", manifest, flags=re.S)
    for mark, value in (("IDENTITY_NAME", values["name"]), ("PUBLISHER_DISPLAY_NAME", values["display_name"]),
                        ("PUBLISHER", values["publisher"]), ("VERSION", args.version)):
        manifest = manifest.replace(f"@@{mark}@@", escape(value, {'"': "&quot;"}))
    args.dist.mkdir(parents=True, exist_ok=True)
    target = args.dist.resolve() / (f"pdfleak_{args.version}_x64.msix" if real else "PLACEHOLDER_pdfleak_x64.msix")
    with tempfile.TemporaryDirectory(dir=HERE / "out") as tmp:
        stage, work = pathlib.Path(tmp) / "stage", pathlib.Path(tmp)
        shutil.copytree(HERE / "msix" / "Assets", stage / "Assets")
        for file in ["pdfleak-app.exe", "WebView2Loader.dll", *NOTICES]:
            shutil.copyfile(PROGRAM / file, stage / file)
        shutil.copyfile(ROOT / "LICENSE", stage / "LICENSE.txt")
        (stage / "AppxManifest.xml").write_text(manifest, "utf-8")
        # resources.pri lets Windows pick the right icon for each size and theme.
        pri = sdk("makepri.exe")
        run(pri, "createconfig", "/cf", work / "pri.xml", "/dq", "en-US", "/pv", "10.0.0", "/o")
        config = (work / "pri.xml").read_text("utf-8-sig")
        config = re.sub(r"<packaging>.*?</packaging>", "", config, flags=re.S)  # one package, not split by scale
        (work / "pri.xml").write_text(config, "utf-8")
        run(pri, "new", "/pr", stage, "/cf", work / "pri.xml", "/mn", stage / "AppxManifest.xml", "/of", stage / "resources.pri", "/o")
        packed = work / "packed.msix"
        run(sdk("makeappx.exe"), "pack", "/d", stage, "/p", packed, "/h", "SHA256", "/o")
        check_package(packed)
        shutil.copyfile(packed, target)
    print(f"{target}  {target.stat().st_size:,} bytes")
    print("  Name                 ", values["name"])
    print("  Publisher            ", values["publisher"])
    print("  PublisherDisplayName ", values["display_name"])
    if not real:
        print("  NOT for upload: these are placeholders.")


def main():
    # A console with an old code page must not stop the build because of a name.
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(errors="backslashreplace")
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--name", help="Package/Identity/Name")
    ap.add_argument("--publisher", help="Package/Identity/Publisher, begins with CN=")
    ap.add_argument("--display-name", help="Package/Properties/PublisherDisplayName")
    ap.add_argument("--version", default="1.0.0.0", help="must end in .0; raise it for every update")
    ap.add_argument("--dist", type=pathlib.Path, default=HERE / "out" / "dist", help="folder for the package")
    args = ap.parse_args()
    given = [args.name, args.publisher, args.display_name]
    if any(given) and not all(given):
        ap.error("give --name, --publisher and --display-name together")
    if args.name and not re.fullmatch(r"[A-Za-z0-9.-]{3,50}", args.name):
        ap.error("--name should look like 12345Someone.pdfleak")
    if args.publisher and not args.publisher.startswith("CN="):
        ap.error("--publisher should begin with CN=")
    if not re.fullmatch(r"[1-9]\d{0,4}\.\d{1,5}\.\d{1,5}\.0", args.version):
        ap.error("--version should look like 1.0.0.0, with 0 at the end")
    prepare_web.main()
    compile_program()
    refuse_private("pdfleak-app.exe", (PROGRAM / "pdfleak-app.exe").read_bytes())
    write_notices()
    pack_msix(args)


if __name__ == "__main__":
    main()
