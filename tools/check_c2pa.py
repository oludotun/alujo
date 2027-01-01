"""Exercise the release CLI with disposable signing credentials and synthetic PCM."""
import datetime as dt
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import wave

import c2pa
from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec


def credentials():
    ca = ec.generate_private_key(ec.SECP256R1())
    leaf = ec.generate_private_key(ec.SECP256R1())
    now = dt.datetime.now(dt.timezone.utc)

    def name(label):
        return x509.Name([x509.NameAttribute(x509.NameOID.ORGANIZATION_NAME, "Alujo test"),
                          x509.NameAttribute(x509.NameOID.COMMON_NAME, label)])

    def issue(key, root):
        cert = (x509.CertificateBuilder()
                .subject_name(name("Local root" if root else "Temporary test"))
                .issuer_name(name("Local root")).public_key(key.public_key())
                .serial_number(x509.random_serial_number())
                .not_valid_before(now - dt.timedelta(days=1))
                .not_valid_after(now + dt.timedelta(days=1))
                .add_extension(x509.BasicConstraints(ca=root, path_length=None), True)
                .add_extension(x509.KeyUsage(not root, False, False, False, False,
                                              root, root, False, False), True)
                .add_extension(x509.SubjectKeyIdentifier.from_public_key(key.public_key()), False)
                .add_extension(x509.AuthorityKeyIdentifier.from_issuer_public_key(ca.public_key()), False))
        if not root:
            cert = cert.add_extension(x509.ExtendedKeyUsage([x509.ExtendedKeyUsageOID.EMAIL_PROTECTION]), False)
        return cert.sign(ca, hashes.SHA256()).public_bytes(serialization.Encoding.PEM)

    return issue(leaf, False) + issue(ca, True), leaf.private_bytes(
        serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption())


def check(exe, tmp):
    cert, key = credentials()
    (tmp / "chain.pem").write_bytes(cert)
    (tmp / "sign.pem").write_bytes(key)
    env = dict(os.environ, ALUJO_C2PA_PYTHON=sys.executable, ALUJO_C2PA_CERT=str(tmp / "chain.pem"),
               ALUJO_C2PA_KEY=str(tmp / "sign.pem"), ALUJO_HOME=str(tmp / "home"))
    song = tmp / "session"

    def run(*args, fail=False):
        result = subprocess.run([exe, *args, "--json"], capture_output=True, env=env, cwd=tmp)
        if fail:
            assert result.returncode != 0, args
            return
        assert result.returncode == 0, (args, result.stderr, result.stdout[:250])
        return json.loads(result.stdout)

    run("new", song)
    for i in (1, 2):
        path = tmp / f"private {i}.wav"
        with wave.open(str(path), "wb") as f:
            f.setparams((2, 2, 48000, 0, "NONE", ""))
            f.writeframes(bytes([0, i, 0, i]) * 2400)
        extra = [] if i == 1 else ["--model", "synthetic-fixture", "--licence", "test",
                                    "--seed", "7", "--prompt-hash", "b" * 64]
        run("import", song, path, *extra)
    index = run("provenance", song)
    assert len(index["clips"]) == 2
    for fmt in ("wav", "flac", "aiff", "rf64"):
        common = ["export", song, "--format", fmt, "--verified", "--stems"]
        plain = run(*common)
        originals = [(song / row["file"]).read_bytes() for row in plain["outputs"]]
        result = run(*common, "--c2pa")
        assert result["models"] == ["synthetic-fixture"]
        assert len(result["outputs"]) == 3
        assert run("verify", song / "receipt.json")["verified"]
        types = set()
        for row, expected in zip(result["outputs"], originals, strict=True):
            audio = song / row["file"]
            assert audio.read_bytes() == expected
            summary = row["provenance"]
            data = json.loads((song / summary["file"]).read_bytes())
            assert "private " not in str(data) and str(tmp) not in str(data)
            status = run("verify-c2pa", audio)
            assert status["signature_valid"] and not status["trusted"]
            manifest = (song / summary["c2pa"]).read_bytes()
            with audio.open("rb") as src, c2pa.Reader("audio/" + ("wav" if fmt == "rf64" else fmt), src, manifest) as reader:
                actions = next(a["data"]["actions"] for a in reader.get_active_manifest()["assertions"]
                               if a["label"] == "c2pa.actions.v2")
                assert reader.get_validation_state() == "Valid"
                types.add(actions[-1]["digitalSourceType"].split("/")[-1])
            if row["name"] == "master":
                assert data["contains_generated"] and data["contains_original_recording"]
            else:
                assert data["contains_generated"] != data["contains_original_recording"]
        assert types == {"compositeSynthetic", "digitalCreation", "trainedAlgorithmicMedia"}
        master = song / result["file"]
        for file in [master, song / result["provenance"]["file"], song / result["provenance"]["c2pa"]]:
            initial = file.read_bytes()
            changed = bytearray(initial)
            changed[len(changed) // 2] ^= 1
            file.write_bytes(changed)
            run("verify-c2pa", master, fail=True)
            run("verify", song / "receipt.json", fail=True)
            file.write_bytes(initial)
        previous = tuple(f.read_bytes() for f in sorted(master.parent.glob(master.name + "*")))
        (tmp / "sign.pem").write_bytes(b"unusable")
        run(*common, "--c2pa", fail=True)
        run(*common, fail=True)
        assert previous == tuple(f.read_bytes() for f in sorted(master.parent.glob(master.name + "*")))
        (tmp / "sign.pem").write_bytes(key)
        print(fmt, "master and stems passed. PCM files unchanged. Tampering and failed replacement rejected.")
    run("export", song, "--format", "midi", "--c2pa", fail=True)
    assert not (song / "song.mid").exists()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        check(Path(sys.argv[1]).resolve(), Path(directory))
