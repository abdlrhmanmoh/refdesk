# subject.onnx

The small version of U-2-Net (u2netp), which finds the subject of a picture. Meant to be built into the program; nothing uses `refdesk-cutout` yet.

- Source: <https://github.com/xuebinqin/U-2-Net>, the published model in ONNX form, unchanged. It is the same file the
  web version of Refdesk ships as `web/vendor/cutout/subject.onnx`.
- Copyright the U-2-Net authors (Xuebin Qin and others), Apache License 2.0, in `LICENSE-APACHE`.
- SHA-256: `309c8469258dda742793dce0ebea8e6dd393174f89934733ecc8b14c76f4ddd8`
- Size: 4,574,861 bytes.

It is run with `rten`, which reads ONNX files as they are, so there is no conversion step. Loading takes a few
milliseconds and happens at the first cut that needs it.
