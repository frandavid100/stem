# Escribe imágenes en el registro de GitHub, en base64, para poder verlas sin descargar el paquete.
param([Parameter(Mandatory, ValueFromRemainingArguments)][string[]]$Files)
foreach ($file in $Files | Where-Object { Test-Path $_ }) {
    "::group::image $(Split-Path $file -Leaf)"
    [Convert]::ToBase64String([IO.File]::ReadAllBytes((Resolve-Path $file))) -replace '(.{4000})', "`$1`n"
    '::endgroup::'
}
