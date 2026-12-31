//! The child owns the parent HWND, message queue and plugin lifetime.
//! The audio graph is never blocked by this separate editing session.
use super::*;
use clack_extensions::gui::{GuiApiType, GuiConfiguration, GuiSize, PluginGui, Window};
use std::{ptr, time::Duration};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    UI::WindowsAndMessaging::*,
};

pub struct Parent(HWND);
impl Parent {
    pub fn new(w: i32, h: i32, resize: bool) -> io::Result<Self> {
        if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) {
            return Err(error("editor dimensions"));
        }
        let style = WS_OVERLAPPED
            | WS_CAPTION
            | WS_SYSMENU
            | WS_CLIPCHILDREN
            | if resize { WS_THICKFRAME } else { 0 };
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        // SAFETY: predefined system class, constant terminated strings, no borrowed creation data.
        unsafe {
            if AdjustWindowRect(&mut rect, style, 0) == 0 {
                return Err(io::Error::last_os_error());
            }
            let hwnd = CreateWindowExW(
                0,
                windows_sys::w!("STATIC"),
                windows_sys::w!("Alujo · Close to apply"),
                style,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                rect.right - rect.left,
                rect.bottom - rect.top,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            );
            if hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(hwnd))
        }
    }
    pub fn hwnd(&self) -> HWND {
        self.0
    }
    pub fn run(&self, mut update: impl FnMut(i32, i32) -> io::Result<()>) -> io::Result<()> {
        // SAFETY: pump only this thread's queue. Close is intercepted to detach the
        // embedded view before destroying the parent, including error returns.
        unsafe {
            ShowWindow(self.0, SW_SHOWNORMAL);
            let mut msg = MSG::default();
            loop {
                while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if msg.message == WM_QUIT || (msg.message == WM_CLOSE && msg.hwnd == self.0) {
                        return Ok(());
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let mut rect = RECT::default();
                if GetClientRect(self.0, &mut rect) == 0 {
                    return Ok(());
                }
                if rect.right > 0 && rect.bottom > 0 {
                    update(rect.right, rect.bottom)?
                }
                std::thread::sleep(Duration::from_millis(12));
            }
        }
    }
}
impl Drop for Parent {
    fn drop(&mut self) {
        // SAFETY: owned HWND on the creating thread.
        unsafe {
            DestroyWindow(self.0);
        }
    }
}
fn values(effect: &mut Effect) -> io::Result<std::collections::BTreeMap<u32, f64>> {
    let h = effect.instance.plugin_handle();
    let mut values = std::collections::BTreeMap::new();
    if let Some(params) = h.get_extension::<PluginParams>() {
        let mut buf = ParamInfoBuffer::new();
        for i in 0..params.count(&h).min(4096) {
            if let Some(p) = params.get_info(&h, i, &mut buf)
                && !p
                    .flags
                    .intersects(ParamInfoFlags::IS_HIDDEN | ParamInfoFlags::IS_READONLY)
                && let Some(v) = params.get_value(&h, p.id)
                && v.is_finite()
            {
                values.insert(p.id.get(), v);
            }
        }
    }
    Ok(values)
}
pub fn clap(effect: &mut Effect) -> io::Result<Vec<u8>> {
    let before = values(effect)?;
    let h = effect.instance.plugin_handle();
    let gui = h
        .get_extension::<PluginGui>()
        .ok_or_else(|| error("no CLAP editor"))?;
    gui.create(
        &h,
        GuiConfiguration {
            api_type: GuiApiType::WIN32,
            is_floating: false,
        },
    )
    .map_err(|_| error("create editor"))?;
    let mut parent = None;
    let result = (|| {
        let h = effect.instance.plugin_handle();
        let mut size = gui
            .get_size(&h)
            .ok_or_else(|| error("missing editor size"))?;
        let resize = gui.can_resize(&h);
        let window = parent.insert(Parent::new(size.width as i32, size.height as i32, resize)?);
        // SAFETY: parent remains alive until after gui.destroy on every exit path.
        unsafe { gui.set_parent(&h, Window::from_win32_hwnd(window.hwnd())) }
            .map_err(|_| error("attach editor"))?;
        gui.show(&h).map_err(|_| error("show editor"))?;
        window.run(|w, h| {
            effect.service()?;
            let requested = GuiSize {
                width: w as u32,
                height: h as u32,
            };
            if resize && requested != size {
                let h = effect.instance.plugin_handle();
                let _ = gui.set_size(&h, gui.adjust_size(&h, requested).unwrap_or(requested));
                size = requested;
            }
            Ok(())
        })
    })();
    let h = effect.instance.plugin_handle();
    let _ = gui.hide(&h);
    gui.destroy(&h);
    result?;
    let changes: Vec<_> = values(effect)?
        .into_iter()
        .filter(|(id, v)| before.get(id) != Some(v))
        .collect();
    Ok(serde_json::to_vec(&changes)?)
}
