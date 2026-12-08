//! Keeps the Mac from idle-sleeping while Claude works, as `caffeinate -i`
//! does (Swift's `KeepAwake`): the display may sleep and the screen may
//! lock, but the work goes on. Closing the lid still sleeps the Mac.
//!
//! The app holds one for the sessions it runs itself, `titan-agentd` one
//! for the sessions it keeps, so the work goes on whether or not Titan is
//! open. Elsewhere (Linux) there is no idle sleep to hold off.

pub struct KeepAwake {
    reason: String,
    #[cfg(target_os = "macos")]
    assertion: u32,
    held: bool,
}

impl KeepAwake {
    pub fn new(reason: &str) -> Self {
        Self {
            reason: reason.into(),
            #[cfg(target_os = "macos")]
            assertion: 0,
            held: false,
        }
    }

    pub fn is_held(&self) -> bool {
        self.held
    }

    /// `on_battery: false` holds only while the Mac runs on power. Call it
    /// again now and then (agentd does every few seconds), so unplugging
    /// lets go.
    pub fn hold(&mut self, on: bool, on_battery: bool) {
        let on = on && (on_battery || on_power());
        if on == self.held {
            return;
        }
        #[cfg(target_os = "macos")]
        {
            if on {
                match mac::create(&self.reason) {
                    Some(id) => self.assertion = id,
                    None => return,
                }
            } else {
                mac::release(self.assertion);
                self.assertion = 0;
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = &self.reason;
        self.held = on;
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        self.hold(false, true);
    }
}

/// Whether the Mac runs on AC power (always, for one without a battery).
pub fn on_power() -> bool {
    #[cfg(target_os = "macos")]
    return mac::on_power();
    #[cfg(not(target_os = "macos"))]
    true
}

/// The idle-sleep assertions a process holds, by name, as `pmset -g
/// assertions` lists them (for checks).
pub fn assertions_of(pid: i32) -> Vec<String> {
    let Ok(out) = std::process::Command::new("/usr/bin/pmset").args(["-g", "assertions"]).output() else { return Vec::new() };
    let text = String::from_utf8_lossy(&out.stdout);
    let marker = format!("pid {pid}(");
    text.lines()
        .filter(|l| l.contains(&marker) && l.contains("PreventUserIdleSystemSleep"))
        .filter_map(|l| l.split("named: \"").nth(1).map(|n| n.trim_end_matches('"').to_string()))
        .collect()
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{c_char, c_void};

    type CFStringRef = *const c_void;
    type CFTypeRef = *const c_void;

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPMAssertionCreateWithName(kind: CFStringRef, level: u32, name: CFStringRef, id: *mut u32) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
        fn IOPSCopyPowerSourcesInfo() -> CFTypeRef;
        fn IOPSGetProvidingPowerSourceType(info: CFTypeRef) -> CFStringRef;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithCString(alloc: *const c_void, s: *const c_char, encoding: u32) -> CFStringRef;
        fn CFStringGetCString(s: CFStringRef, buffer: *mut c_char, size: isize, encoding: u32) -> bool;
        fn CFRelease(cf: CFTypeRef);
    }

    const UTF8: u32 = 0x0800_0100;

    fn cf(s: &str) -> CFStringRef {
        let c = std::ffi::CString::new(s).unwrap_or_default();
        // SAFETY: a valid C string; the result is released by the caller.
        unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), UTF8) }
    }

    pub fn create(reason: &str) -> Option<u32> {
        let kind = cf("PreventUserIdleSystemSleep");
        let name = cf(reason);
        let mut id = 0u32;
        // SAFETY: CF strings made above, released after; level 255 is On.
        let result = unsafe { IOPMAssertionCreateWithName(kind, 255, name, &mut id) };
        unsafe {
            CFRelease(kind);
            CFRelease(name);
        }
        (result == 0).then_some(id)
    }

    pub fn release(id: u32) {
        // SAFETY: an assertion this process took.
        unsafe { IOPMAssertionRelease(id) };
    }

    pub fn on_power() -> bool {
        // SAFETY: the info is a +1 object, released here; the type string
        // is borrowed from it and copied out before.
        unsafe {
            let info = IOPSCopyPowerSourcesInfo();
            if info.is_null() {
                return true;
            }
            let kind = IOPSGetProvidingPowerSourceType(info);
            let mut buffer = [0 as c_char; 64];
            let ok = !kind.is_null() && CFStringGetCString(kind, buffer.as_mut_ptr(), buffer.len() as isize, UTF8);
            CFRelease(info);
            !ok || std::ffi::CStr::from_ptr(buffer.as_ptr()).to_string_lossy() == "AC Power"
        }
    }
}
