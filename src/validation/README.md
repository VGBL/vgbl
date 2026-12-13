# Image validation

`ImageValidator` checks a [VGBL](../../README.md) application’s header, target, payload bounds, entry point, and CRC32. If the checks pass, it returns a `LaunchTarget` for the board to start.
