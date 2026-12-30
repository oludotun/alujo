# Finding sounds and mixing in Graphite

## Audition sounds before adding them

- Open the Browser with **Alt+B**. Select a project sound to focus its
  track, or choose **Synths** or **Drum kits** to browse the factory bank.
  Double-click a row or choose **Preview**. **Stop** ends the audition.
  Use **Add track** to create a new instrument and clip.
- Use **Folders → Add sample folder** to index a local library. The scan
  looks inside subfolders and skips symbolic links encountered during
  traversal. Choose **Refresh file index** after adding files on disk.
  Removing a folder from the Browser leaves its files intact.
- **Files** includes audio, MIDI, SoundFont and SFZ files. Use **Import**
  to add the selection to the song. Only audio files can be auditioned
  before import. The file list indexes paths without decoding samples.
- Click the star beside a selected sound to save it in **Favourites**.
  Type space-separated tags below the sound name. Search matches names,
  file paths and tags. **Collections** lets you create a named set,
  toggle the selected sound's membership and filter the list by a set.
  A new collection includes the selected sound.
- The Browser remembers folders, tags, favourites and collections in your
  local preferences. File tags are keyed by path. Moving a file on disk
  changes that key.

### Matching a loop

Add a tag such as `100bpm` or `Bb` if the filename lacks one. A later
tag takes priority over a filename token. Select an audio file and choose
a preview mode.

| Mode | Playback |
|---|---|
| Original | Original speed and pitch |
| Tempo | Speed ratio equals the song BPM at the playhead divided by the source BPM. Linear tempo ramps are interpolated. |
| Key | Transpose to the closest occurrence of the current song tonic, leaving the source scale quality unchanged. |

The preview uses resampling. Tempo matching also affects pitch, and key
matching also affects tempo. For example, previewing a 100 BPM loop at
120 BPM speeds it up by 20%. The controls use supplied metadata and do
not analyse the source to infer a key or BPM. Import keeps the source
timing. Independent stretching and pitch shifting belong to Phase 3.

## Export a song

Choose **Export song** from the project menu or press **Ctrl+E**. Choose
WAV or AIFF at 16, 24 or 32 bits, or FLAC at 16 or 24 bits. Set the optional
loudness target and peak ceiling, then choose a file. The worker renders
a snapshot of the committed stereo mix at the project rate. Edits made
during rendering belong to the next export. Use the CLI for stems and
a verification receipt.

## Edit tracks and draw a filter sweep

Select a Playlist row and open **Track** to move or delete it. Deleting
a track asks for confirmation. Undo restores its clips and routing.
For a sweep, select a synth track, press **A**, choose the synth cutoff
in the parameter list and click to add points. Right-click removes a
point. Use **Automation value at playhead** for a precise value.
Select Master in the mixer to target an inserted master effect.
Touch, Latch and Write still record mixer gestures. Device curves are
drawn or entered manually. A change to an existing curve sends only
the affected range of points to the engine.

## Pan and routing

Open the Mixer with **F9**. New desktop projects use the constant-power
law. Older projects without the setting retain their original balance
coefficients. Select the law on the mixer toolbar. A project edit saves
that choice in the journal. The stereo master stays at unity in the centre.

| Track mode | Effect |
|---|---|
| Balance | Keeps left and right separate. At centre the constant-power law applies a gain of 1/√2 to each channel, approximately −3.01 dB. Legacy balance preserves both channels at unity there. |
| Stereo | Moves the stereo image, narrowing it as the centre approaches either edge. At centre the image retains its original width. |
| Dual | The pan control positions the left input. Right pan positions the right input independently. |

Stereo and Dual use equal-power positioning for each input. When both
inputs reach the same side they sum there, so leave headroom. Automation
and temporary live fader gestures share the same gain matrix as offline
rendering. Holding a parameter overrides its lane only for that control.
When the gesture expires, the lane resumes at the current playhead.

A track routes to the master or another track. Solo follows its main output
and sends downstream. Soloing a group includes its contributing tracks.
A bus that only passes a soloed track through does not add unrelated
siblings. A soloed return keeps its wet feeds. A sidechain detector can
still listen to a hidden track without leaking that track's audio into
the main mix or a shared send. Explicitly muting the key track silences
its detector feed too. Routing loops are rejected before committing.

### Scripting

The [connected session](IPC.md) accepts a project setting and track
changes through the same operations as the controls. Replace the example
track ID with an ID from the current song. Positions range from −1 to 1.

```json
[
  {"op":"project.set","value":{"pan_law":"constant_power"}},
  {"op":"track.update","id":"trk_example","value":{"pan_mode":"dual","pan":-0.8,"pan_right":0.6}}
]
```

Omitted new fields retain the old journal representation. Existing
projects can opt in through `project.set`. Valid laws are `legacy` and
`constant_power`. Valid track modes are `balance`, `stereo` and `dual`.

### Repeatable checks

Run at the repository root. The optional full Browser test creates and
removes 100,000 empty WAV filenames in a dedicated temporary directory.
It exercises directory enumeration and search, without decoding the files.
For playback evidence, compare the counters in the [audio monitor](AUDIO.md)
before and after the scan.

```powershell
cargo test --locked --release -p alujo-kernel --features project --lib engine::
$env:ALUJO_INDEX_100K = '1'
cargo test --manifest-path desktop/Cargo.toml --locked --release --bin alujo-desktop browser:: -- --nocapture
Remove-Item Env:ALUJO_INDEX_100K
```
