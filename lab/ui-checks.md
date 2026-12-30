# Hands-on UI checks on Windows

**Start here.** Double-click [Check Alujo UI.cmd](../Check%20Alujo%20UI.cmd) in the Alujo folder in File Explorer. Choose **Open egui**. On the development ZBook the prototype is already built. The guide stays open while you test.

There are two prototype windows. The large one shows moving meters, blue clips and orange piano-roll notes. The smaller **input check** panel has the controls. Press **Alt+Tab** if a window is hidden behind another. Move the smaller panel beside the large one so you can see changes. The lab uses sample data and makes no changes to your songs.

![The guide opens on check 1 of 8. The Open egui button is at the upper right.](ui-checks.png)

## Try one check now

1. In the small panel, activate **Track 1**. It should read **Track 2**. Try **Clip 1** and **Note 1** too. These three buttons count activations.
2. Move **Scroll**. Watch the blue clips and orange notes shift horizontally. **Zoom** changes spacing. **Selection width** changes the translucent blue rectangle in the lower panel.
3. Return to the guide. Choose **Passed** or **Issue**, enter a short observation, then choose **Next**. For example, “Track 1 became Track 2. Focus disappeared after Alt+Tab.”
4. Choose **Save and close** whenever you want to pause. Close the two prototype windows separately. Running the launcher again restores your place and notes. Prototype counters and text reset on relaunch.

The guide keeps separate answers for egui and Slint. When ready, close the egui windows, select **Slint** in the guide and choose **Open Slint**. In Slint the three sliders from top to bottom are Scroll, Zoom and Selection width. You can leave any check **Pending**. Choose **Unavailable** for a missing device or input method.

## What to try

| Check | Action | What to record |
| --- | --- | --- |
| Two windows | Find both windows, move the panel and watch the meters. | Hidden or frozen windows, difficult placement or missing controls. |
| Keyboard and focus | Use Tab and Shift+Tab in the small panel. Press Space once on each numbered button. Switch windows and back with Alt+Tab. | Whether focus stays visible, each number advances once and you can return to the same control. |
| Screen reader | If Narrator is off, use Windows+Ctrl+Enter to start it. Tab through the panel, listen to the labels and activate each numbered button. Stop Narrator with the same shortcut only if you started it. | The words you heard before and after activation. Check the button names and numbers, text field and all three sliders. A visible label alone is insufficient. |
| Track name | In **Rename track** type **Bass 01**, select **01**, type **02**, then switch windows and back. | The field should retain **Bass 02**. This tests the field only. |
| Composed text | If an input method editor (IME) is already installed, switch to it using Windows+Space. Choose a candidate, commit it, start a second composition and cancel with Escape. Restore the original keyboard. | Whether the chosen text appears exactly once and the cancelled text stays out. Ordinary typing and pasting do not exercise composition. |
| Trackpad | Drag each slider in both directions. In egui try two-finger scrolling over the timeline as well. | Unexpected jumps, reversed or ignored movement, or dragging that continues after release. |
| Pen | Tap one button, drag each slider, then lift and hover. | Extra activations, missed taps, continued dragging or inaccurate positioning. A mouse cannot establish pen behaviour. |
| Display scaling | Note the original scale in **Settings → System → Display**. When convenient try 100%, 150% and 200% on the same display where available. Reopen the prototype at each scale. Restore the original setting. | Record the display and scales actually tried. Look for clipped text and buttons, displaced click targets or unreadable drawings. Leave untested scales pending. |

## Notes and scope

The guide saves answers in `local\ui-checks\review.json` under the repository, with the previous save in `review.json.bak`. Git ignores that folder. Notes stay local and survive `cargo clean`. Do not enter passwords or personal data. Open one guide at a time. On a different laptop, record its model, Windows version and display in the first note.

The [performance run](../docs/results/phase0/zbook.md) uses a separate offscreen renderer. The egui and Slint inspectors test sample controls. They cannot establish screen-reader navigation for all 12,000 timeline items, handwriting support or editing a real song. The Phase 2 product has its own [acceptance tests](../docs/spec/phase-02.md#gate-procedure). Missing equipment or time for these prototype checks does not block desktop development.

## Starting without the guide

Windows PowerShell and the Windows desktop are required. A fresh checkout also needs the Rust toolchain and MSVC described in the [lab instructions](README.md). The launcher builds the lab if the executable is missing. If you update the Rust source, rebuild it explicitly. From the repository root, run the following in PowerShell. Close the first prototype before starting the second.

```powershell
cargo build --locked --release --manifest-path lab/Cargo.toml -p alujo-ui-lab
.\lab\target\release\alujo-ui-lab.exe egui inspect
.\lab\target\release\alujo-ui-lab.exe slint inspect
```

To check navigation and saving with synthetic answers in a separate temporary folder, run `powershell.exe -NoProfile -STA -File lab/ui-checks.ps1 -SelfTest`. This does not certify human input or speech.
