# P5-03 · Audio provenance and C2PA

## Trace a sound

Select a clip and open **Project files → Trace selected clip**. The list shows the source IDs, source types, declared models and original-recording status at the selected revision. For the full project graph, run `alujo provenance SONG --json` with the project directory in place of `SONG`.

Alujo links clips to content and audio hashes. Splitting, unlinking, sampler reuse, freezing and printing retain those links. The `asset.derive` edit captures the parents of a bounce, resample, consolidation or audio merge before the source tracks are replaced. The history survives undo, redo and replay. Project branch merging is covered in [P5-04](versions.md).

An ordinary audio import counts as an original recording. To declare externally generated audio, the project owner can supply the model and licence at import time.

```powershell
alujo import SONG part.wav --model my-model-v1 --licence "Studio licence" --seed 7
```

Optional `--parents` takes comma-separated source IDs from the graph. Optional `--prompt-hash` accepts only a 64-digit hexadecimal digest. A generated part can also contain original audio through its parents. Labels describe declarations and project history. They cannot authenticate authorship, detect undeclared AI or establish rights.

## Export and share

**Export song** writes a readable `.provenance.json` file beside each audio output. The CLI also supports RF64. For a signed delivery, enable **Sign detached C2PA credential** after configuring a signer. Keep all three files together, for example `master.wav`, `master.wav.provenance.json` and `master.wav.c2pa`. Each stem gets its own files. The project has no audio watermarking. Sending the audio alone leaves the origin information behind.

For a selected delivery, share only files listed by the export, including their matching sidecars. Earlier exports can still be present in the parent folder. [Export routing](../phase1/mix-export-fixes.md) follows the actual dry, post-fader or through-master path. Sidechain sources can be listed even when their direct audio is absent. Range metadata conservatively includes earlier clips where an active processor may carry history into the range. Earlier notes may also sustain into the range on a dry tap or a sampler region bus. A listed contributor does not prove its audio is audible.

Review disclosures before sharing. They include source and project identifiers, hashes, clip relationships, model and licence declarations, and optional seed and prompt digest. Alujo omits the input file paths and prompt text. The project receipt and project directory are separate and may contain private information.

```powershell
alujo export SONG --format wav --verified --stems --c2pa
alujo verify-c2pa SONG/exports/master.wav --json
alujo verify SONG/receipt.json --json
```

Omit `--c2pa` for unsigned exports. Use a new name or sign again when a credential already exists. The first verification checks the audio, the signed assertions and the adjacent disclosure. The second also replays the verified project and compares the outputs. Keep the original engine and files for older receipts whose routing, file paths or disclosures have changed. MIDI files are outside this audio workflow.

## Configure optional signing

Use an isolated Python environment with [c2pa-python](https://github.com/contentauth/c2pa-python) 0.39.2. For example, on Windows, run the following from a directory you control. The local P5-03 preview already has a `credential-runtime` folder on the development laptop. Skip the first two commands there.

```powershell
python -m venv credential-runtime
.\credential-runtime\Scripts\python.exe -m pip install c2pa-python==0.39.2
$env:ALUJO_C2PA_PYTHON = (Resolve-Path .\credential-runtime\Scripts\python.exe).Path
$env:ALUJO_C2PA_CERT = 'C:\private\signer-chain.pem'
$env:ALUJO_C2PA_KEY = 'C:\private\signer-key.pem'
.\alujo-desktop.exe
```

Replace the last two paths with the absolute paths to your PEM certificate chain (leaf first) and matching ES256 private key. Keep the key outside the project and restrict access to the signing account. Launch the app or CLI from this shell. Only the Python path is needed to verify an existing credential. Unsigned export needs none of these settings.

Signing runs locally with the [C2PA Python SDK](https://opensource.contentauthenticity.org/docs/c2pa-python/docs/usage/). It binds the complete file and includes a standard actions assertion and the Alujo disclosure under `org.alujo.provenance`. See the [C2PA music guidance](https://spec.c2pa.org/specifications/specifications/2.4/music/guidance_applying_content_credential_music_assets.html). Remote manifest and OCSP fetching are disabled. There is no timestamp service. Check both `signature_valid` and `trusted`. A valid signature with `trusted: false` leaves the signer's identity unconfirmed.

## Validation and limits

- The Windows release checks passed 50 core and CLI tests and 108 desktop tests. The desktop suite skipped 11 tests. Coverage includes split, freeze, audio merge, sampler reuse, source deletion, cycle and missing-parent rejection, receipt replay and changed disclosures.
- Run `python -I -B tools/check_c2pa.py PATH_TO_ALUJO_EXE` with the SDK and `cryptography==51.0.1`. This uses disposable credentials and synthetic samples. WAV, RF64, AIFF and FLAC each passed with a master and two stems. The SDK verified the signature and file binding while reporting the test signer as untrusted. Altering any of the three files failed verification. A failed signing attempt preserved the previous output.
- The signed and unsigned audio files matched byte for byte. A separate synthetic import and master export also matched the previous P5-02 release in all four formats.
- The graph tracks potential sources. Sidechain inputs, matching sampler layers and identical source audio can yield extra entries. Alujo cannot inspect private samples inside third-party plug-ins. Older assets without a known origin conservatively count as recordings. Public certificate trust, other vendors' readers and physical audio capture were outside these checks.
