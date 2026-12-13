# Hardware abstraction layer

The `Hal` trait gives [VGBL](../../README.md) access to the board’s clock, flash, and watchdog. The `Launch` trait lets the board locate an application, check whether it can run, and transfer control to it.
