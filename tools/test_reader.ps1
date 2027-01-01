# Mira la ventana como un lector de pantalla de Windows: con UI Automation, desde otro programa.
# Espera a que algo de ella tenga un nombre como $Expected, una expresión regular; devuelve ese y lo que se ve.
param([Parameter(Mandatory)][IntPtr]$Window, [Parameter(Mandatory)][string]$Expected)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$named = [Windows.Automation.NotCondition]::new(
    [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty, ''))
$names = @()
$end = (Get-Date).AddSeconds(40)
while ((Get-Date) -lt $end) {
    try {
        $root = [Windows.Automation.AutomationElement]::FromHandle($Window)
        $names = @($root.FindAll([Windows.Automation.TreeScope]::Descendants, $named) | ForEach-Object { $_.Current.Name })
    } catch { Write-Host "The window did not answer yet: $($_.Exception.Message)" }
    $found = $names | Where-Object { $_ -cmatch $Expected } | Select-Object -First 1
    if ($found) { return [pscustomobject]@{ Found = $found; All = $names -join ' | ' } }
    Start-Sleep 1
}
throw "A screen reader does not find '$Expected'. It sees $($names.Count) names: $($names -join ' | ')"
