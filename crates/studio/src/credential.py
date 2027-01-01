"""Isolated, offline C2PA worker. Paths come from the host, never from assertions."""
import json
import os
from pathlib import Path
import sys
import tempfile

import c2pa

LABEL = "org.alujo.provenance"
SOURCE = "http://cv.iptc.org/newscodes/digitalsourcetype/"


def actions(record):
    origins = record["origins"].values()
    kinds = {item["kind"] for item in origins} - {"derived"}
    generated = "generated" in kinds
    only_generated = kinds == {"generated"} and not record["contains_original_recording"]
    result = [{"action": "c2pa.created", "digitalSourceType": SOURCE + (
        "trainedAlgorithmicMedia" if only_generated else "digitalCreation")}]
    if generated and not only_generated:
        result.append({"action": "c2pa.mixed", "digitalSourceType": SOURCE + "compositeSynthetic"})
    return result


def run():
    operation, audio, sidecar = sys.argv[1:]
    audio, sidecar = Path(audio), Path(sidecar)
    mime = {".wav": "audio/wav", ".rf64": "audio/wav", ".flac": "audio/flac",
            ".aiff": "audio/aiff", ".aif": "audio/aiff"}[audio.suffix.lower()]
    record = json.load(sys.stdin.buffer)
    context = c2pa.Context.from_dict({"verify": {"remote_manifest_fetch": False, "ocsp_fetch": False}})
    if operation == "sign":
        info = c2pa.C2paSignerInfo(
            "es256", Path(os.environ["ALUJO_C2PA_CERT"]).read_bytes(),
            Path(os.environ["ALUJO_C2PA_KEY"]).read_bytes(), None)
        definition = {
            "claim_generator_info": [{"name": "Alujo"}], "format": mime,
            "title": record["output"],
            "assertions": [
                {"label": "c2pa.actions.v2", "data": {"actions": actions(record)}},
                {"label": LABEL, "data": record},
            ],
        }
        with c2pa.Signer.from_info(info) as signer, c2pa.Builder(definition, context=context) as builder:
            builder.set_no_embed()
            with audio.open("rb") as src, tempfile.TemporaryFile() as dst:
                # Bind the entire unmodified file. FLAC-specific encoding would
                # prepend an ID3 header, invalidating a detached credential.
                manifest = builder.sign(signer, "application/octet-stream", src, dst)
        with sidecar.open("xb") as output:
            output.write(manifest)
    # Read the actual asset, independent of the builder's output stream.
    with audio.open("rb") as src, c2pa.Reader(mime, src, sidecar.read_bytes(), context=context) as reader:
        state = reader.get_validation_state()
        results = reader.get_validation_results()["activeManifest"]
        success = {v["code"] for v in results.get("success", [])}
        failures = {v["code"] for v in results.get("failure", [])}
        assertions = reader.get_active_manifest()["assertions"]
        found = [a["data"] for a in assertions if a["label"] == LABEL]
        history = [a["data"]["actions"] for a in assertions if a["label"] == "c2pa.actions.v2"]
        if (state not in ("Valid", "Trusted")
                or failures - {"signingCredential.untrusted"}
                or not {"claimSignature.validated", "assertion.dataHash.match"} <= success
                or found != [record] or history != [actions(record)]):
            raise ValueError("Credential mismatch")
        print(json.dumps({"signature_valid": True, "trusted": state == "Trusted" and not failures}))


if __name__ == "__main__":
    try:
        run()
    except Exception:
        # Never return signer diagnostics, PEM material or local paths to a client.
        sys.exit(1)
