# FSR temporal upscaling inputs

An optional renderer feature of NVForever's own, not a claim about the original game.
Design and measurements: [fsr-upscaling](../design/fsr-upscaling.md).

- [documented] AMD FSR 3.1.4 rebuilds output-resolution colour from jittered
  render-resolution colour, depth and motion vectors. It replaces temporal anti-aliasing
  and runs before tonemapping and the UI. Motion vectors point from the current pixel to
  its position in the previous frame. A camera cut needs a history reset. A texture mip
  bias of log2(render/display) − 1 keeps texture detail at the display's level. Source:
  <https://gpuopen.com/manuals/fidelityfx_sdk/techniques/super-resolution-upscaler/>.
- [documented] AMD's standard scale ratios are Native AA 1, Quality 1.5, Balanced 1.7,
  Performance 2 and Ultra Performance 3, and its jitter helpers use a Halton (2, 3)
  sequence. Source: the same guide, and the MIT shaders in
  `engine/vendor/wgpu-ffx/shaders/include/fsr3upscaler`.
- [documented: `engine/Cargo.lock`, `nvf-assets/src/first_person_depth.wesl`,
  `nvforever/src/taa.rs`] NVForever uses Bevy 0.20.1 and wgpu 30.0.1, reverse infinite-Z
  perspective cameras, and its own depth encoding for first-person meshes. Its TAA
  reprojects with the camera alone, which is not enough for FSR's moving objects.
- [documented: `engine/vendor/bevy_pbr/src/prepass/prepass.wesl`,
  `nvf-assets/src/nif_prepass.wesl`, `nvforever/src/grass.wesl`, `nvforever/src/tree.wesl`]
  Bevy's prepass motion is current minus previous UV, without the
  jitter, so FSR gets minus the render size as its vector scale. The NIF prepass keeps the
  previous transforms and skinning; grass and tree vertices also need the previous frame's
  wind and billboard turn.
- [engineering choice] Water, refraction and blended particles keep their depth and blend
  behaviour. A mask made from the opaque-only and the final HDR colour lowers FSR's
  accumulation where those surfaces change the image.
- [design, #5440] Native TAA allocates both histories at the post-process destination
  texture extent. A size change starts a new history. If either history differs from
  that destination at draw time, TAA skips the pass and keeps the current picture.
  [design] Only a recorded draw advances ping-pong history and makes it valid. A
  skipped pass resets accumulation on the next draw, even at the same extent.
  [hypothesis] The reported resize with FSR active left the viewport at the previous
  size when native TAA returned, so allocating from the viewport could create a new
  history larger than the destination even after the old history was retired.
- [design] An effective temporal upscaler (FSR or DLSS) replaces native TAA, and TAA leaves
  nothing behind when it is turned off while the game runs: no TAA pass runs on a view that no
  longer carries the TAA marker, and the TAA pass state and history on that view are dropped
  the same frame (#2955; `taa.rs` `drop_stale`). Bevy removes only the extracted marker from
  the render-world entity, which lives on [documented: bevy_extract 0.20.1
  `sync_component.rs`, the removal observer removes `SyncComponent::Target`, by default the
  component itself]. Native TAA is enabled when TAA is the anti-aliasing choice and the
  effective upscaler is Off (`upscaler.rs` `effective_temporal`, `graphics.rs` `apply`): a
  requested upscaler that cannot run (FSR unsupported, DLSS unavailable) leaves native TAA
  on, but DLSS requested while FSR draws and Streamline is not loaded keeps FSR drawing until
  a restart, and TAA stays off. TAA turned on again starts its history over on its first
  pass that runs (while its pipeline still compiles, `prepare` has already logged `taa: on`
  and the pass skips the frame).
- [engineering choice] Vulkan only to begin with. Other backends keep native rendering.
  No frame generation.

Sources, licences and the changes to the vendored code: `engine/vendor/README.md`.

## Optional signed Vulkan DLLs

- SDK artifact verification, 2026-11-29. Downloaded the two files from the official tag's
  [`Kits/FidelityFX/signedbin/`](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/tree/v2.4.0/Kits/FidelityFX/signedbin/)
  for the [AMD FSR SDK 2.4.0 release](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/releases/tag/v2.4.0).
  The Windows Authenticode status was Valid for both. Both certificates had subject
  `CN=Advanced Micro Devices, O=Advanced Micro Devices, S=California, C=US`.

  | Filename | Bytes | SHA-256 |
  | --- | ---: | --- |
  | `amd_fidelityfx_loader_vk.dll` | 39,184 | `38a56a01fb3565c0757d9f5c1e4e69de4b65e5f2e5769b323b200dc1f142bab9` |
  | `amd_fidelityfx_upscaler_vk.dll` | 36,135,696 | `4a7e895af6e0b615d40a84d59eb8c2b1054ad91cdd0c739567940270d51bdab7` |

- [documented: AMD FSR SDK v2.4.0, Effect DLL lookup and release notes] The SDK's Vulkan
  loader searches already loaded modules, then the application's directory, then the
  loader's own directory for effect DLLs. The v2.4.0 release lists the upscaling provider
  as 4.1.2 with FSR 3.1.6 also available in the SDK.
  See [AMD FSR API, Effect DLL lookup](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/blob/v2.4.0/Kits/FidelityFX/docs/getting-started/ffx-api.md#effect-dll-lookup)
  and the [release notes](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/releases/tag/v2.4.0).
- Windows validation, 2026-11-29. NVForever's cache-only verifier accepted both release files.
  Windows loaded the verified pair with System32 import search and found all five API exports
  in the loader. This check stopped before creating a Vulkan upscaling context.
- [observed 2026-12-01, #5046] The two Vulkan DLLs installed by the launcher
  produced gameplay frames in Goodsprings with stock `FalloutNV.esm` on a GeForce
  GTX 1060. The game selected FSR 3.1 Quality, and dispatched at 853x480 -> 1280x720.
  The context log reads `FSR: downloaded AMD FidelityFX SDK 2.4.0 initialized provider 3.1.6`. The dispatch used the verified loader
  in `ffx/`, with frame generation off.
- [documented: Microsoft Learn, WINTRUST_FILE_INFO, WINTRUST_DATA and WTHelperGetProvCertFromChain]
  Windows WinTrust can verify a file through a handle and use its local cache for certificate
  validation. The provider state exposes the certificate chain for the verified signer.
  See [WINTRUST_FILE_INFO](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/ns-wintrust-wintrust_file_info),
  [WINTRUST_DATA](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/ns-wintrust-wintrust_data),
  and [WTHelperGetProvCertFromChain](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/nf-wintrust-wthelpergetprovcertfromchain).
- [documented: Microsoft Learn, DLL redirection, GetFinalPathNameByHandleW, FILE_ID_INFO and FILE_RENAME_INFO]
  Windows application DLL redirection can override full-path loads when the executable has
  a sibling `.local` file or directory. Windows exposes the final path and file ID through
  the open file handle. The handle-based rename can refuse an existing destination.
  See [DLL redirection](https://learn.microsoft.com/en-us/windows/win32/dlls/dynamic-link-library-redirection),
  [GetFinalPathNameByHandleW](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-getfinalpathnamebyhandlew),
  [FILE_ID_INFO](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_id_info),
  and [FILE_RENAME_INFO](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_rename_info).
- Windows validation, 2026-11-29. The NTFS staging probe returned access denied when renaming
  by directory handle with a child open. The same rename succeeded after the child
  closed. It also failed with the child sharing delete access.
- [documented: Microsoft Learn, NtCreateFile and OBJECT_ATTRIBUTES] A handle-relative
  `NtCreateFile` open uses the supplied directory handle as its root. On success the
  call returns an open handle and `IoStatusBlock.Information` reports whether it created
  or opened the object. See [NtCreateFile](https://learn.microsoft.com/en-us/windows/win32/api/winternl/nf-winternl-ntcreatefile)
  and [OBJECT_ATTRIBUTES](https://learn.microsoft.com/en-us/windows/win32/api/ntdef/ns-ntdef-_object_attributes).
- [design] NVForever creates staging relative to the held program directory and retains the
  handle returned by the creation call. It opens staged children with reparse traversal disabled.
- Windows validation, 2026-11-30. Windows loaded both official AMD DLLs by full path with
  `LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SAFE_CURRENT_DIRS`.
  Replacing the safe-current-directory flag with `LOAD_LIBRARY_REQUIRE_SIGNED_TARGET`
  returned Windows error 577 for both files despite the valid Authenticode check.
  See [LoadLibraryExW](https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-loadlibraryexw).
