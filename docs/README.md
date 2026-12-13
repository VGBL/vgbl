# VGBL boot sequence

[VGBL](../README.md) uses the [hardware abstraction layer](../src/hal/README.md) to locate an application in flash, reads its [segment header](../src/segment/README.md), and [validates the image](../src/validation/README.md) before handing control to the application.
