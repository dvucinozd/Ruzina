# Passes only -UacProfile of build_legacy.py's flags. For the deck screen images (--slint-ui,
# --usb-stick, --fill-iram, --soak-autoplay, --screen-still, --fill-gap-cycle,
# --contention-bench, --no-wifi), call build_legacy.py directly; see "Build recipes" in
# ../README.md.
param(
    [Parameter(Mandatory=$true)][string]$Idf,
    [Parameter(Mandatory=$true)][string]$Output,
    [ValidateSet('deck-engine')][string]$Variant='deck-engine',
    [string]$Python='python',
    [string]$Wsl,
    [string]$CargoHome,
    [string]$RustupHome,
    [switch]$UacProfile
)
$ErrorActionPreference='Stop'
$buildArgs=@("$PSScriptRoot/build_legacy.py",'--idf',$Idf,'--output',$Output,'--variant',$Variant)
if($Wsl){$buildArgs+=@('--wsl',$Wsl)}
if($CargoHome){$buildArgs+=@('--cargo-home',$CargoHome)}
if($RustupHome){$buildArgs+=@('--rustup-home',$RustupHome)}
if($UacProfile){$buildArgs+='--uac-profile'}
& $Python @buildArgs
exit $LASTEXITCODE
