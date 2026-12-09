# Bundled Microsoft C++ runtime

Five x64 DLLs from the Microsoft Visual C++ Redistributable, committed here so
that both the packaged payload and source-mode venv can run ONNX Runtime (and
any other compiled extension that needs the MSVC runtime) even on a machine
where the redistributable was never installed.

| file | size (bytes) | required by |
|---|---|---|
| `msvcp140.dll` | 643512 | `onnxruntime\capi\onnxruntime.dll` |
| `msvcp140_1.dll` | 35768 | `onnxruntime\capi\onnxruntime.dll` |
| `vcruntime140.dll` | 178616 | `onnxruntime.dll`, `aiohttp\_websocket\mask*.pyd` |
| `vcruntime140_1.dll` | 50112 | `onnxruntime.dll` |
| `vcomp140.dll` | 212920 | OpenMP runtime for compiled extensions (historically `paddle\libs\mkldnn.dll`; paddle is no longer bundled after the ONNX migration, kept as a defensive dependency) |

`api-ms-win-crt-*.dll` (the UCRT) are part of Windows 10/11 and are not
shipped. `api-ms-win-core-path-l1-1-0.dll` is only needed on Windows 7, which
is unsupported.

## Origin

- Source: `C:\Windows\System32` on the build machine.
- Version: Microsoft Visual C++ Redistributable **14.51.36247.0**, x64,
  unmodified. Verify with
  `(Get-Item backend\_vcruntime\*.dll).VersionInfo.FileVersion`.
- Redistribution terms: see `THIRD-PARTY-NOTICES.md` at the repo root.

## Consumers

- `desktop/scripts/build-app.ps1` copies these into `payload/runtimes/python`
  (beside the embedded `python.exe`).
- `start.bat` copies them into `backend\.venv\Scripts` on bootstrap when
  `vcomp140.dll` is missing there.

## Refreshing after a redistributable update

1. Re-copy the five files from `C:\Windows\System32` (the command is in the
   plan/README history; plain `Copy-Item`).
2. Check each is a 64-bit PE (`machine=0x8664`) and record the new sizes and
   version above.
3. Re-run the dependency probe over the installed payload to confirm the
   requirement list still holds, e.g.
   `dumpbin /dependents` (or `objdump -p`) on
   `onnxruntime\capi\onnxruntime.dll`.
4. Update `THIRD-PARTY-NOTICES.md` with the new versions.
