"""Prepare pinned native inputs for the Windows x64 build in target/."""
import hashlib
import os
import shlex
import sys
import tempfile
import urllib.request
import zipfile
from pathlib import Path

CACHE = Path(__file__).resolve().parent / "target/asio-build"
SDK = ("https://download.steinberg.net/sdk_downloads/ASIO-SDK_2.3.5_2026-12-10.zip",
       "ef5c3d2d6ce0ee83adfd90dad9fc1c77a7e0e82e46218312ff610919503d8da6")
CLANG = ("https://api.nuget.org/v3-flatcontainer/libclang.runtime.win-x64/"
         "21.1.8/libclang.runtime.win-x64.21.1.8.nupkg",
         "1296aa72d506a3511e3f509f4966365133af9c935d301a63ec2242bd8c3180ce")


def fetch(name, source):
    url, expected = source
    archive = CACHE / (name + ".zip")
    if not archive.exists():
        with tempfile.TemporaryDirectory(dir=CACHE) as tmp:
            download = Path(tmp) / "download"
            with urllib.request.urlopen(url, timeout=120) as reply, download.open("wb") as out:
                while chunk := reply.read(256 * 1024):
                    out.write(chunk)
            if hashlib.sha256(download.read_bytes()).hexdigest() != expected:
                raise RuntimeError(f"Unexpected SHA-256 for {url}")
            download.replace(archive)
    if hashlib.sha256(archive.read_bytes()).hexdigest() != expected:
        raise RuntimeError(f"Incorrect SHA-256 for {archive}")
    return archive


def prepare():
    if sys.platform != "win32":
        raise RuntimeError("The ASIO toolchain is Windows-only")
    CACHE.mkdir(parents=True, exist_ok=True)
    sdk = CACHE / "ASIOSDK"
    dll = "runtimes/win-x64/native/libclang.dll"
    with zipfile.ZipFile(fetch("sdk", SDK)) as package:
        package.extractall(CACHE)
    with zipfile.ZipFile(fetch("clang", CLANG)) as package:
        package.extract(dll, CACHE / "clang")
    # asio-sys adds common/ and host/. SDK 2.3.5 also includes
    # host/pc/asiolist.h relative to the root, in both C++ and bindgen.
    include = "-I" + shlex.quote(sdk.as_posix())
    os.environ.update(CPAL_ASIO_DIR=str(sdk),
                      LIBCLANG_PATH=str((CACHE / "clang" / dll).parent),
                      CC_SHELL_ESCAPED_FLAGS="1")
    for key in ("CXXFLAGS", "BINDGEN_EXTRA_CLANG_ARGS"):
        os.environ[key] = (os.environ.get(key, "") + " " + include).strip()
    return sdk


if __name__ == "__main__":
    prepare()
    import subprocess
    raise SystemExit(subprocess.call(["cargo", *sys.argv[1:]]))
