use super::GainPluginMainThread;
use clack_extensions::gui::*;
use clack_plugin::prelude::*;

impl PluginGuiImpl for GainPluginMainThread<'_> {
    fn is_api_supported(&self, c: GuiConfiguration) -> bool {
        !c.is_floating && c.api_type == GuiApiType::WIN32
    }
    fn get_preferred_api(&self) -> Option<GuiConfiguration<'_>> {
        None
    }
    fn create(&self, c: GuiConfiguration) -> Result<(), PluginError> {
        assert!(self.is_api_supported(c));
        Ok(())
    }
    fn destroy(&self) {}
    fn set_scale(&self, _: f64) -> Result<(), PluginError> {
        Ok(())
    }
    fn get_size(&self) -> Option<GuiSize> {
        Some(GuiSize {
            width: 240,
            height: 100,
        })
    }
    fn can_resize(&self) -> bool {
        true
    }
    fn set_size(&self, size: GuiSize) -> Result<(), PluginError> {
        let params = &self.shared.params;
        super::window::resized(size.width, size.height, params.get_volume() == 0.5, "clap");
        params.set_volume(0.375);
        Ok(())
    }
    fn set_parent(&self, window: Window) -> Result<(), PluginError> {
        super::window::attach(window.as_win32_hwnd().unwrap());
        Ok(())
    }
    fn set_transient(&self, _: Window) -> Result<(), PluginError> {
        Ok(())
    }
    fn show(&self) -> Result<(), PluginError> {
        Ok(())
    }
    fn hide(&self) -> Result<(), PluginError> {
        Ok(())
    }
}
