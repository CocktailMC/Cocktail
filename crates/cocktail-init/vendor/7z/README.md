# Bundled 7-Zip CLI

Cocktail ships a standalone 7-Zip console binary so custom instance packs
(`.7z` / `.zip` / `.tar.gz` / `.xz`) can be extracted without a system install.

| Platform | Binary | Upstream |
|----------|--------|----------|
| Windows x64 | `windows-x64/7za.exe` | [7-Zip Extra 25.01](https://github.com/ip7z/7zip/releases/tag/25.01) `x64/7za.exe` |
| Windows ARM64 | `windows-arm64/7za.exe` | same Extra package `arm64/7za.exe` |
| Linux x64 | `linux-x64/7zzs` | [7-Zip 25.01 linux-x64](https://github.com/ip7z/7zip/releases/tag/25.01) static `7zzs` |
| Linux ARM64 | `linux-arm64/7zzs` | [7-Zip 25.01 linux-arm64](https://github.com/ip7z/7zip/releases/download/25.01/7z2501-linux-arm64.tar.xz) static `7zzs` |

The upstream Linux ARM64 archive SHA-256 is
`39c5140f02ce4436599303c59a149f654cb1bbc47cdc105a942120d747ae040d`.

Licensing: 7-Zip Extra is GNU LGPL (see `License.txt`). The CLI is invoked as a
separate process; Cocktail itself remains Apache-2.0.
