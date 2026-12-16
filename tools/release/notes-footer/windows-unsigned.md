## Windows may warn about this download

The Windows programs in this release are not code-signed yet, so Windows cannot name a
publisher for them. When you start `nvforever-launcher.exe` or `nvforever.exe` for the
first time, SmartScreen may show **Windows protected your PC** and call the publisher
unknown. That warning is about the missing signature, not something found in the files.

Before you run them anyway:

- Download only from this releases page
  (https://github.com/LootJunkieAzza/NVForever/releases), never from a mirror or a re-upload.
- Compare the archive's checksum with the line for it in `SHA256SUMS.txt` on this page.
  On Windows, in PowerShell: `Get-FileHash .\NVForever-<version>-x86_64-pc-windows-msvc.zip`
  (SHA256 is the default); on Linux: `sha256sum -c SHA256SUMS.txt --ignore-missing`.

If both match, open the details on the SmartScreen prompt and choose to run the program.
If Microsoft Defender itself reports one of
these files as a threat, please open an issue with the detection name.
