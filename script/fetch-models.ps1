# SPDX-License-Identifier: AGPL-3.0-only
# Fetches the Sense embedding model and ONNX Runtime into models/ (MatterLite-Sense.md §13.4),
# on Windows. script/fetch-models.sh is the same for Linux and macOS.
#
#   script/fetch-models.ps1            # into models/
#   script/fetch-models.ps1 C:\dir     # into C:\dir
#
# - model_qint8.onnx and tokenizer.json: paraphrase-multilingual-MiniLM-L12-v2 (Apache-2.0) at
#   a pinned revision of its Hugging Face repository, the int8 ONNX export.
# - onnxruntime.dll: Microsoft's CPU build of ONNX Runtime (MIT), from its NuGet package at a
#   pinned version, with its licence and third-party notices.
#
# Every download is checked against its SHA-256; files already there and correct are kept.
# Nothing about the user or the machine is sent.

param([string]$Out = (Join-Path (Split-Path $PSScriptRoot) "models"))
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

$ModelRev = "e8f8c211226b894fcb81acc59f3b34ba3efd5f42"
$ModelBase = "https://huggingface.co/sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2/resolve/$ModelRev"
$OrtVersion = "1.31.1"
$OrtPackage = "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/$OrtVersion/microsoft.ml.onnxruntime.$OrtVersion.nupkg"
$OrtPackageSha = "6871ccbc97f3d5bdb4095a1dcec33aa78d56f6ed8de5980ef5fa1d9f2e7c679a"

function Get-Sha([string]$Path) { (Get-FileHash -Algorithm SHA256 $Path).Hash.ToLower() }

# Downloads $Url to $Path unless it is there with $Sha; fails on a wrong checksum.
function Get-Checked([string]$Url, [string]$Path, [string]$Sha) {
    if ((Test-Path $Path) -and (Get-Sha $Path) -eq $Sha) { "ok    $(Split-Path -Leaf $Path)"; return }
    "fetch $(Split-Path -Leaf $Path)"
    $part = "$Path.part"
    Invoke-WebRequest -Uri $Url -OutFile $part -UserAgent "matterlite-fetch-models" -UseBasicParsing
    $got = Get-Sha $part
    if ($got -ne $Sha) { Remove-Item $part; throw "fetch-models: $Url has SHA-256 $got, expected $Sha" }
    Move-Item -Force $part $Path
}

$rid = switch ($env:PROCESSOR_ARCHITECTURE) {
    "AMD64" { "win-x64" }
    "ARM64" { "win-arm64" }
    default { throw "fetch-models: no ONNX Runtime build for $env:PROCESSOR_ARCHITECTURE" }
}
New-Item -ItemType Directory -Force $Out | Out-Null

Get-Checked "$ModelBase/onnx/model_qint8_avx512.onnx" (Join-Path $Out "model_qint8.onnx") `
    "783fea82d71a58179b830a4dbd2d58447e640609e98eedf9ffa12622d375a672"
Get-Checked "$ModelBase/tokenizer.json" (Join-Path $Out "tokenizer.json") `
    "2c3387be76557bd40970cec13153b3bbf80407865484b209e655e5e4729076b8"

# ONNX Runtime: the package holds every platform; only this one's library is kept.
$stamp = Join-Path $Out ".onnxruntime-$OrtVersion-$rid"
if ((Test-Path $stamp) -and (Test-Path (Join-Path $Out "onnxruntime.dll"))) {
    "ok    onnxruntime.dll ($OrtVersion, $rid)"
} else {
    $package = Join-Path $Out "onnxruntime.nupkg"
    Get-Checked $OrtPackage $package $OrtPackageSha
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [IO.Compression.ZipFile]::OpenRead($package)
    try {
        foreach ($pair in @(
                @("runtimes/$rid/native/onnxruntime.dll", "onnxruntime.dll"),
                @("LICENSE", "onnxruntime-LICENSE.txt"),
                @("ThirdPartyNotices.txt", "onnxruntime-ThirdPartyNotices.txt"))) {
            $entry = $zip.GetEntry($pair[0])
            if (-not $entry) { throw "fetch-models: $($pair[0]) isn't in the ONNX Runtime package" }
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $Out $pair[1]), $true)
        }
    } finally { $zip.Dispose() }
    Remove-Item $package
    Get-ChildItem $Out -Filter ".onnxruntime-*" -Force | Remove-Item -Force
    New-Item -ItemType File $stamp | Out-Null
    "ok    onnxruntime.dll ($OrtVersion, $rid)"
}

@"
Sense embedding model and runtime for MatterLite (MatterLite-Sense.md §13.4).

model_qint8.onnx, tokenizer.json
  sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2, revision $ModelRev,
  int8 ONNX export. Licence: Apache-2.0 (https://www.apache.org/licenses/LICENSE-2.0).
  https://huggingface.co/sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2

onnxruntime (.dll, .so or .dylib)
  ONNX Runtime $OrtVersion, Microsoft's CPU build (NuGet Microsoft.ML.OnnxRuntime).
  Licence: MIT (onnxruntime-LICENSE.txt); third-party notices in
  onnxruntime-ThirdPartyNotices.txt.

Without this folder MatterLite analyses chats without a model.
"@ | Set-Content -Encoding utf8 (Join-Path $Out "README.txt")
"models in $Out"
