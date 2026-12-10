use crate::boot::LaunchTarget;

/// Platform checks and handoff for an executable that runs in place.
pub trait Launch {
    fn can_launch(&self, target: LaunchTarget) -> bool;

    /// # Safety
    /// The target must have passed image and platform validation and remain unchanged.
    /// The caller must quiesce any bootloader peripherals that could affect the application.
    unsafe fn launch(&mut self, target: LaunchTarget) -> !;
}
