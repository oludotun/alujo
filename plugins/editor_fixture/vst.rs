use super::*;
pub struct View {
    pub handler: vst3::ComPtr<IComponentHandler>,
    pub gain: std::rc::Rc<Cell<f64>>,
    pub fail: bool,
}
impl Class for View {
    type Interfaces = (IPlugView,);
}
impl IPlugViewTrait for View {
    unsafe fn isPlatformTypeSupported(&self, _: FIDString) -> tresult {
        kResultTrue
    }
    unsafe fn attached(&self, parent: *mut c_void, _: FIDString) -> tresult {
        super::window::attach(parent);
        kResultOk
    }
    unsafe fn removed(&self) -> tresult {
        kResultOk
    }
    unsafe fn onWheel(&self, _: f32) -> tresult {
        kResultFalse
    }
    unsafe fn onKeyDown(&self, _: char16, _: i16, _: i16) -> tresult {
        kResultFalse
    }
    unsafe fn onKeyUp(&self, _: char16, _: i16, _: i16) -> tresult {
        kResultFalse
    }
    unsafe fn getSize(&self, size: *mut ViewRect) -> tresult {
        *size = ViewRect {
            left: 0,
            top: 0,
            right: 240,
            bottom: 100,
        };
        kResultOk
    }
    unsafe fn onSize(&self, size: *mut ViewRect) -> tresult {
        let s = &*size;
        super::window::resized(
            (s.right - s.left) as u32,
            (s.bottom - s.top) as u32,
            self.fail,
            "vst3",
        );
        assert_eq!(self.handler.beginEdit(0), kResultOk);
        assert_eq!(self.handler.performEdit(0, 0.25), kResultOk);
        assert_eq!(self.handler.endEdit(0), kResultOk);
        // The final value is only visible through the controller refresh.
        self.gain.set(0.375);
        self.handler
            .restartComponent(RestartFlags_::kParamValuesChanged)
    }
    unsafe fn onFocus(&self, _: TBool) -> tresult {
        kResultOk
    }
    unsafe fn setFrame(&self, _: *mut IPlugFrame) -> tresult {
        kResultOk
    }
    unsafe fn canResize(&self) -> tresult {
        kResultTrue
    }
    unsafe fn checkSizeConstraint(&self, _: *mut ViewRect) -> tresult {
        kResultOk
    }
}
