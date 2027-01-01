use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, Debug)]
pub enum Editor {
    #[default]
    Rack,
    Piano,
    Mix,
    Devices,
    Automation,
    History,
    Diagnostics,
    Structure,
    Hidden,
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, Debug)]
pub enum Dock {
    #[default]
    Float,
    Bottom,
    Full,
    Window,
}
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Layout {
    pub inspector: bool,
    pub width: f32,
    pub browser: bool,
    pub editor: Editor,
    pub dock: Dock,
    pub detached_browser: bool,
    pub detached_inspector: bool,
    pub zoom: f32,
}
impl Default for Layout {
    fn default() -> Self {
        Self {
            inspector: false,
            width: 256.,
            browser: true,
            editor: Editor::Rack,
            dock: Dock::Float,
            detached_browser: false,
            detached_inspector: false,
            zoom: 1.,
        }
    }
}
#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Prefs {
    pub layout: Layout,
    pub disconnect_grace: Option<u64>,
    pub saved: BTreeMap<String, Layout>,
    pub keys: BTreeMap<String, String>,
    pub recent: Vec<PathBuf>,
    pub stars: BTreeSet<String>,
    pub folders: BTreeSet<PathBuf>,
    pub tags: BTreeMap<String, String>,
    pub collections: BTreeMap<String, BTreeSet<String>>,
}
pub use alujo_desktop::plugins::home;
impl Prefs {
    pub fn load(dir: &Path) -> Self {
        let mut p: Self = std::fs::read(dir.join("workspace.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        p.layout.width = p.layout.width.clamp(205., 600.);
        p.layout.zoom = p.layout.zoom.clamp(0.7, 2.);
        p
    }
    pub fn save(&self, dir: &Path) -> alujo_studio::Result<()> {
        std::fs::create_dir_all(dir)?;
        alujo_studio::store::atomic(
            &dir.join("workspace.json"),
            &serde_json::to_vec_pretty(self)?,
        )
    }
    pub fn remember(&mut self, path: PathBuf) {
        self.recent.retain(|p| p != &path);
        self.recent.insert(0, path);
        self.recent.truncate(12)
    }
    pub fn preset(&mut self, name: &str) {
        self.keys.clear();
        for (id, chord) in match name {
            "Live" => &[
                ("mix", "Tab"),
                ("piano", "Shift+Tab"),
                ("add", "Cmd+T"),
                ("loop", "Cmd+L"),
            ][..],
            "Logic" => &[
                ("mix", "X"),
                ("piano", "P"),
                ("loop", "C"),
                ("inspector", "I"),
            ],
            _ => &[],
        } {
            self.keys.insert(id.to_string(), chord.to_string());
        }
    }
    pub fn binding(&self, c: &Command) -> &str {
        self.keys.get(c.id).map_or(c.key, String::as_str)
    }
}
pub struct Command {
    pub id: &'static str,
    pub title: &'static str,
    pub key: &'static str,
    pub operation: Option<&'static str>,
}
macro_rules! commands{($(($id:literal,$title:literal,$key:literal $(,$op:literal)?)),+$(,)?)=>{pub const COMMANDS:&[Command]=&[$(Command{id:$id,title:$title,key:$key,operation:commands!(@op $($op)?)}),+];};(@op $op:literal)=>{Some($op)};(@op)=>{None}}
commands![
    ("palette", "Find a command", "Cmd+K"),
    ("new", "New beat project", "Cmd+N"),
    ("open", "Open project", "Cmd+O"),
    ("save", "Save checkpoint", "Cmd+S"),
    ("export", "Export song", "Cmd+E"),
    ("track_up", "Move track up", "Cmd+Alt+Up", "track.move"),
    (
        "track_down",
        "Move track down",
        "Cmd+Alt+Down",
        "track.move"
    ),
    (
        "track_delete",
        "Delete track",
        "Cmd+Shift+Delete",
        "track.delete"
    ),
    (
        "track_properties",
        "Track settings and routing",
        "Alt+T",
        "track.update"
    ),
    (
        "tempo_edit",
        "Edit tempo and signature",
        "Shift+T",
        "tempo.write"
    ),
    (
        "gain_up",
        "Raise track fader 1 dB",
        "Alt+Plus",
        "track.update"
    ),
    (
        "gain_down",
        "Lower track fader 1 dB",
        "Alt+Minus",
        "track.update"
    ),
    (
        "tempo_up",
        "Increase tempo 1 BPM",
        "Cmd+Plus",
        "tempo.write"
    ),
    (
        "tempo_down",
        "Decrease tempo 1 BPM",
        "Cmd+Minus",
        "tempo.write"
    ),
    (
        "device_settings",
        "Edit device parameters and chain",
        "Shift+F8",
        "param.set"
    ),
    (
        "lane_edit",
        "Edit automation points",
        "Shift+A",
        "param.automate"
    ),
    (
        "routing",
        "Edit sends and routing",
        "Shift+F9",
        "send.create"
    ),
    (
        "song_map",
        "Edit markers, meter, keys and sections",
        "Shift+F4",
        "section.create"
    ),
    (
        "clip_settings",
        "Edit clip length and pattern",
        "Shift+I",
        "clip.update"
    ),
    (
        "edit_notes",
        "Edit note properties",
        "Shift+F7",
        "content.update"
    ),
    ("notes_all", "Select all piano notes", "Cmd+Alt+A"),
    ("notes_copy", "Copy selected notes", "Cmd+C"),
    ("notes_cut", "Cut selected notes", "Cmd+X", "notes.delete"),
    ("notes_paste", "Paste notes at cursor", "Cmd+V", "notes.add"),
    (
        "notes_delete",
        "Delete selected notes",
        "Shift+Delete",
        "notes.delete"
    ),
    (
        "notes_duplicate",
        "Duplicate selected notes",
        "Alt+D",
        "notes.add"
    ),
    (
        "notes_mute",
        "Mute selected notes",
        "Shift+M",
        "notes.update"
    ),
    (
        "notes_earlier",
        "Move notes earlier",
        "Cmd+Left",
        "notes.update"
    ),
    (
        "notes_later",
        "Move notes later",
        "Cmd+Right",
        "notes.update"
    ),
    ("notes_up", "Transpose notes up", "Cmd+Up", "notes.update"),
    (
        "notes_down",
        "Transpose notes down",
        "Cmd+Down",
        "notes.update"
    ),
    ("browser", "Toggle browser", "Alt+B"),
    ("inspector", "Toggle Inspector", "Alt+I"),
    ("layout", "Workspace and shortcuts", "F10"),
    ("arrange", "Playlist", "F5"),
    ("rack", "Channel rack", "F6"),
    ("piano", "Piano roll", "F7"),
    ("mix", "Mixer", "F9"),
    ("history", "History and versions", "Cmd+H"),
    ("devices", "Devices", "F8"),
    ("automation", "Automation", "A"),
    ("structure", "Sections and tempo", "F4"),
    ("diagnostics", "Audio and diagnostics", "F12"),
    ("expand", "Expand / restore editor", "F11"),
    ("detach", "Detach / dock editor", "Shift+F11"),
    ("play", "Play / pause", "Space"),
    ("stop", "Stop", "Home"),
    ("loop", "Loop selection", "L"),
    ("click", "Metronome", "M"),
    ("undo", "Undo", "Cmd+Z", "history.undo"),
    ("redo", "Redo", "Cmd+Shift+Z", "history.redo"),
    ("add", "Add instrument", "Cmd+T", "track.create"),
    ("clip", "Create clip", "Insert", "clip.create"),
    ("note", "Enter note", "N", "notes.add"),
    ("mute", "Mute track", "Alt+M", "track.update"),
    ("solo", "Solo track", "Alt+S", "track.update"),
    ("copy", "Duplicate", "Cmd+D", "clip.duplicate"),
    (
        "linked",
        "Duplicate linked",
        "Cmd+Shift+D",
        "clip.duplicate"
    ),
    ("unique", "Make unique", "Cmd+U", "clip.unlink"),
    ("split", "Split at playhead", "S", "clip.split"),
    ("delete", "Delete selected clips", "Delete", "clip.delete"),
    ("all", "Select all clips", "Cmd+A"),
    ("earlier", "Move earlier", "Alt+Left", "clip.move"),
    ("later", "Move later", "Alt+Right", "clip.move"),
    ("above", "Move to previous track", "Alt+Up", "clip.move"),
    ("below", "Move to next track", "Alt+Down", "clip.move"),
    ("shorter", "Shorten", "Alt+Shift+Left", "clip.resize"),
    ("longer", "Lengthen", "Alt+Shift+Right", "clip.resize"),
    ("previous", "Previous clip", "Left"),
    ("next", "Next clip", "Right"),
    ("up", "Previous track", "Up"),
    ("down", "Next track", "Down"),
    ("extend_previous", "Extend selection left", "Shift+Left"),
    ("extend_next", "Extend selection right", "Shift+Right"),
    ("extend_up", "Extend selection up", "Shift+Up"),
    ("extend_down", "Extend selection down", "Shift+Down"),
    ("in", "Zoom in", "Plus"),
    ("out", "Zoom out", "Minus"),
    ("fit", "Fit selection", "Z"),
    ("fitall", "Fit project", "Shift+Z"),
    ("version", "Name version", "Cmd+Shift+S", "version.name"),
    ("agent", "Show agent edits", "Alt+A")
];
pub fn chord(key: Key, m: Modifiers) -> String {
    let mut s = String::new();
    if m.command {
        s.push_str("Cmd+")
    }
    if m.alt {
        s.push_str("Alt+")
    }
    if m.shift && key != Key::Plus {
        s.push_str("Shift+")
    }
    s + match key {
        Key::ArrowLeft => "Left",
        Key::ArrowRight => "Right",
        Key::ArrowUp => "Up",
        Key::ArrowDown => "Down",
        Key::Plus | Key::Equals => "Plus",
        Key::Minus => "Minus",
        _ => key.name(),
    }
}
pub fn label(s: &str) -> String {
    if cfg!(target_os = "macos") {
        s.to_string()
    } else {
        s.replace("Cmd+", "Ctrl+")
    }
}
// Commands opening a parameter editor accept the same edits from its
// pointer controls, keyboard entry and contextual shortcuts.
pub fn editor_operations(id: &str) -> Option<&'static [&'static str]> {
    Some(match id {
        "track_properties" => &["track.update"],
        "clip_settings" => &["clip.update"],
        "comments" => &[
            "comment.create",
            "comment.update",
            "comment.resolve",
            "comment.reopen",
            "comment.repin",
            "comment.delete",
        ],
        "audio_edit" => &[
            "clip.split",
            "comment.ripple",
            "param.automate",
            "clip.create",
            "clip.delete",
            "clip.update",
            "content.create",
            "notes.add",
            "automation.splice",
            "automation.clear",
            "track.create",
            "device.insert",
        ],
        "tempo_edit" => &["tempo.write"],
        "edit_notes" => &[
            "notes.write",
            "notes.add",
            "notes.delete",
            "notes.update",
            "content.update",
        ],
        "routing" => &[
            "send.create",
            "send.update",
            "send.delete",
            "project.set",
            "track.update",
        ],
        "device_settings" => &[
            "track.create",
            "track.update",
            "clip.delete",
            "clip.create",
            "asset.register",
            "asset.derive",
            "send.create",
            "content.create",
            "preset.save",
            "preset.load",
            "device.replace",
            "device.insert",
            "device.update",
            "device.move",
            "device.remove",
            "param.set",
        ],
        "lane_edit" => &[
            "param.automate",
            "automation.splice",
            "automation.clear",
            "track.update",
        ],
        "song_map" => &[
            "clip.split",
            "comment.repin",
            "section.create",
            "section.update",
            "section.delete",
            "marker.create",
            "marker.update",
            "marker.delete",
            "clip.create",
            "clip.update",
            "key.write",
            "tempo.write",
            "meter.write",
            "chord.write",
            "automation.splice",
            "automation.clear",
            "param.automate",
        ],
        _ => return None,
    })
}
// A compound command can prepare content or devices, but must include
// its declared song operation before it can enter the engine queue.
pub fn declared_edit(id: &str, ops: &[Value]) -> bool {
    if ops.is_empty()
        || !ops.iter().all(|v| {
            v["op"]
                .as_str()
                .is_some_and(|op| alujo_studio::ops::OPS.contains(&op))
        })
    {
        return false;
    }
    if let Some(allowed) = editor_operations(id) {
        return ops
            .iter()
            .all(|v| allowed.contains(&v["op"].as_str().unwrap_or_default()));
    }
    if matches!(
        id,
        "notes_cut"
            | "notes_delete"
            | "notes_earlier"
            | "notes_later"
            | "notes_up"
            | "notes_down"
            | "notes_mute"
    ) && ops.len() == 1
        && ops[0]["op"] == "content.update"
        && ops[0]["value"]["notes"].is_object()
    {
        return true;
    }
    COMMANDS
        .iter()
        .find(|c| c.id == id)
        .and_then(|c| c.operation)
        .is_some_and(|expected| ops.iter().any(|v| v["op"] == expected))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_editor_submissions_use_the_command_guard() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut sinks = 0;
        for file in std::fs::read_dir(dir).unwrap().flatten() {
            let path = file.path();
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let src = std::fs::read_to_string(&path).unwrap();
            let compact = src.split_whitespace().collect::<String>();
            let calls = compact.matches(&["client", ".edit_at("].concat()).count()
                + compact.matches(&["client", ".edit("].concat()).count();
            if calls > 0 {
                assert!(
                    path.ends_with("commands.rs"),
                    "undeclared submission in {path:?}"
                );
            }
            sinks += calls;
        }
        assert_eq!(sinks, 1);
    }
    #[test]
    fn view_commands_cannot_submit_song_edits() {
        let (_, _, batch) = add_track("keys", "instrument", 0);
        assert!(declared_edit("add", &batch));
        assert!(!declared_edit("add", &[]));
        assert!(!declared_edit("delete", &batch));
        assert!(!declared_edit("unknown", &batch));
        for c in COMMANDS.iter().filter(|c| c.operation.is_none()) {
            assert!(!declared_edit(c.id, &batch));
        }
    }
    #[test]
    fn inspector_round_trip() {
        let dir = std::env::temp_dir().join(format!("alujo-layout-{}", std::process::id()));
        let mut p = Prefs::default();
        p.layout.width = 313.5;
        for visible in [true, false, true] {
            p.layout.inspector = visible;
            p.save(&dir).unwrap();
            p = Prefs::load(&dir);
            assert_eq!(p.layout.width, 313.5);
            assert_eq!(p.layout.inspector, visible);
        }
        std::fs::remove_file(dir.join("workspace.json")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn commands_have_valid_unique_bindings() {
        for set in ["FL Studio", "Live", "Logic"] {
            let mut p = Prefs::default();
            p.preset(set);
            let mut keys = BTreeSet::new();
            for c in COMMANDS {
                assert!(keys.insert(p.binding(c)), "{} {}", set, c.id);
                if let Some(op) = c.operation {
                    assert!(alujo_studio::ops::OPS.contains(&op))
                }
            }
        }
    }
}
