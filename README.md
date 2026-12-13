# vgbl

VGBL is a `no_std` Rust bootloader. `Bootloader` uses `BootPolicy` to decide when to serve diagnostics or launch a validated application. The board supplies the hardware interfaces, and `BootEngine` handles diagnostic operations such as programming flash.
