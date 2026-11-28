# Windows PowerShell 5.1+. Only accepts a trusted local acceptance build. Leaves evidence in a fresh TEMP directory.
param([Parameter(Mandatory=$true)][string]$Executable)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$exe = (Get-Item -LiteralPath $Executable).FullName
$title = 'NyakoWordbook · 隔离验收'
# Refuse ordinary binaries before launch: even merely starting one could initialize the real database.
$image = [Text.Encoding]::UTF8.GetString([IO.File]::ReadAllBytes($exe))
if (!$image.Contains('io.nyako.wordbook.acceptance') -or !$image.Contains($title)) { throw 'Not an acceptance build. Rebuild with --features acceptance.' }
$image = $null
$root = Join-Path ([IO.Path]::GetTempPath()) ('nyako-study-' + [guid]::NewGuid())
$null = New-Item -Path $root -ItemType Directory -ErrorAction Stop
$null = New-Item -Path (Join-Path $root '.nyako-acceptance') -ItemType File -ErrorAction Stop
Write-Host "Study acceptance evidence: $root"
$oldEnv = @{}
foreach ($key in @('NYAKO_ACCEPTANCE_ROOT','NYAKO_ACCEPTANCE_MEASURE','WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS')) { $oldEnv[$key] = [Environment]::GetEnvironmentVariable($key,'Process') }
$library = '学习验收词库'
$button = [Windows.Automation.ControlType]::Button
$edit = [Windows.Automation.ControlType]::Edit
$box = [Windows.Automation.ControlType]::CheckBox
$desc = [Windows.Automation.TreeScope]::Descendants
$all = [Windows.Automation.Condition]::TrueCondition
$script:app = $null
$script:window = $null
$phase = '启动'

function Wait-For([string]$Label, [scriptblock]$Probe) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    do {
        if ($script:app.HasExited) { throw "App exited: $Label" }
        $result = & $Probe
        if ($null -ne $result -and $result -ne $false) { return $result }
        Start-Sleep -Milliseconds 100
    } while ($watch.Elapsed.TotalSeconds -lt 25)
    throw "Timeout: $Label"
}
function Start-App {
    $script:window = $null
    $script:app = Start-Process -FilePath $exe -PassThru
    $pidCondition = New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::ProcessIdProperty,$script:app.Id)
    $script:window = Wait-For 'acceptance window' { [Windows.Automation.AutomationElement]::RootElement.FindFirst([Windows.Automation.TreeScope]::Children,$pidCondition) }
    if ($script:window.Current.Name -cne $title) { throw 'Wrong window title; no input sent.' }
    $null = Element '学习与复习' $button
    if (!(Test-Path -LiteralPath (Join-Path $root 'data\main.sqlite3') -PathType Leaf)) { throw 'Isolated database not found; no input sent.' }
}
function Close-App {
    if (!$script:app.CloseMainWindow() -or !$script:app.WaitForExit(15000)) { throw 'Window did not close' }
}
function Element([string]$Name, $Type) {
    $conditions = [Windows.Automation.Condition[]]@(
        (New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::NameProperty,$Name)),
        (New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::ControlTypeProperty,$Type))
    )
    $condition = New-Object Windows.Automation.AndCondition(,$conditions)
    Wait-For $Name { $script:window.FindFirst($desc,$condition) }
}
function Invoke-Control($Control) {
    $null = Wait-For $Control.Current.Name { $Control.Current.IsEnabled }
    $expand = $null
    if ($Control.TryGetCurrentPattern([Windows.Automation.ExpandCollapsePattern]::Pattern,[ref]$expand)) {
        if ($expand.Current.ExpandCollapseState -ne [Windows.Automation.ExpandCollapseState]::Expanded) { $expand.Expand() }
    } else { $Control.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke() }
}
function Click([string]$Name) { Invoke-Control (Element $Name $button) }
function Fill([string]$Name,[string]$Value) {
    $inputControl = Element $Name $edit
    $pattern = $inputControl.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
    $pattern.SetValue($Value)
    $null = Wait-For "value: $Name" { $pattern.Current.Value -ceq $Value }
}
function Add-Word([string]$Word,[string]$Kana,[string]$Meaning) {
    Click '新增词条'; Fill '写法（必填）' $Word; Fill '假名（必填）' $Kana; Fill '释义' $Meaning
    Click '所属词库'
    $membership = (Element $library $box).GetCurrentPattern([Windows.Automation.TogglePattern]::Pattern)
    if ($membership.Current.ToggleState -ne [Windows.Automation.ToggleState]::On) { $membership.Toggle() }
    Click '保存词条'; $null = Element "选择 $Word" $box
}
function Assert-Text([string]$Expected) {
    $null = Wait-For $Expected {
        $names = $script:window.FindAll($desc,$all) | ForEach-Object { $_.Current.Name }
        return (($names -join ' ').Contains($Expected))
    }
}
function Rate-Easy([string]$Word,[string]$Meaning) {
    $null = Element '显示答案' $button; Assert-Text $Word; Click '显示答案'; Assert-Text $Meaning
    # The accessible button name includes a localized due date. Match its invariant rating prefix only.
    $onlyButtons = New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::ControlTypeProperty,$button)
    $easy = Wait-For '4 轻松' { $script:window.FindAll($desc,$onlyButtons) | Where-Object { $_.Current.Name -match '^4\s*轻松' } | Select-Object -First 1 }
    Invoke-Control $easy
    Assert-Text '本次已评分 1 次'
}
try {
    $env:NYAKO_ACCEPTANCE_ROOT = $root
    [Environment]::SetEnvironmentVariable('NYAKO_ACCEPTANCE_MEASURE',$null,'Process')
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--force-renderer-accessibility'
    Start-App
    $phase = '建库与录入'; Click '新建词库'; Fill '词库名称 最多 100 个字符' $library; Click '保存词库'
    $null = Element "编辑词库 $library" $button
    Add-Word '朝顔' 'あさがお' '牵牛花'; Add-Word '夕顔' 'ゆうがお' '葫芦花'
    $phase = '首张评分'; Click '学习与复习'; Click '开始学习'; Rate-Easy '朝顔' '牵牛花'
    $null = Element '显示答案' $button; Assert-Text '夕顔'; Click '结束并返回词库'; $null = Element '学习与复习' $button; Close-App
    $phase = '重启续学'; Start-App; Click '学习与复习'; Click '开始学习'
    Rate-Easy '夕顔' '葫芦花'; Assert-Text '现在没有待学词条'; Click '结束并返回词库'; $null = Element '学习与复习' $button; Close-App
    @{passed=$true; case='two cards / score / close / restart / continue'; exe_sha256=(Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash; data_root=$root} | ConvertTo-Json | Set-Content -Encoding UTF8 (Join-Path $root 'study-result.json')
    Write-Host "PASS: $(Join-Path $root 'study-result.json')"
} catch {
    "Phase: $phase`n$($_.Exception.Message)" | Set-Content -Encoding UTF8 (Join-Path $root 'study-failure.txt')
    throw
} finally {
    if ($null -ne $script:app -and !$script:app.HasExited) { $null = $script:app.CloseMainWindow() }
    foreach ($key in $oldEnv.Keys) { [Environment]::SetEnvironmentVariable($key,$oldEnv[$key],'Process') }
}
