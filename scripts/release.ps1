#Requires -Version 7
<#
.SYNOPSIS
Builds, signs and publishes the Pathway Windows installer to GitHub releases on Medalink/pathway-app.

.DESCRIPTION
  release.ps1 -Lane beta [-AppSha <40-hex>] [-Version x.y.z]
                                              build remote main as <next>-beta and publish a prerelease;
                                              <next> is the highest x.y.z of any tag plus one patch (0.0.1 -> 0.0.2),
                                              or 0.0.1 when there is no version tag yet; -Version sets <next>;
                                              it stops if <next> already has a beta; -AppSha builds that commit
                                              (an ancestor of main) instead of main
  release.ps1 -Lane release [-From v0.0.1-beta]
                                              rebuild the SAME commit as that beta (default: the newest beta
                                              for the next version) at <x> and publish the latest release v<x>
  -DryRun                                     build and sign into <Root>\<version>; publish nothing

Versions come from tags only; no committed file holds one. The exported source has its `0.0.0-dev` placeholder
replaced with the version in the root Cargo.toml and in Cargo.lock, and the version is passed to tauri with --config.

Machine-specific settings are never in this public repository. Each comes from its parameter, then its environment
variable, then `release.local.json` in the repository root (ignored by git):

  parameter       environment variable     release.local.json key
  -Root           PATHWAY_RELEASE_ROOT     scratch      (working copies and output; required)
  -SignCommand    PATHWAY_SIGN_COMMAND     signCommand  (sign-command.json: {cmd, args with one %1})
  -TargetDir      PATHWAY_TARGET_DIR       targetDir    (cargo target folder; default <Root>\target-release)
  -UpdaterKey     PATHWAY_UPDATER_KEY      updaterKey   (private minisign key of the updater; required)
  -ToolCache      (none)                   toolCache    (folder %LOCALAPPDATA%\tauri must be a junction to)

The installer is signed with Azure Artifact Signing through the cached `az login`. Nothing is published unless it
verifies as Valid with a timestamp, both before upload and again after downloading it. After the Authenticode
signature the installer is signed with the updater key (minisign) and `latest.json` lists it. The fixed
`beta-channel` prerelease holds the feed of the Beta track, replaced whenever the new version is newer.

A release is created as a draft, filled, checked, then published, so a failed upload never leaves a half release.
See docs/RELEASING.md.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('beta', 'release')][string]$Lane,
    [string]$From,
    [string]$Version,
    [string]$AppSha,
    [switch]$DryRun,
    [string]$Root,
    [string]$AppRepo = 'Medalink/pathway-app',
    [string]$SignCommand,
    [string]$TargetDir,
    [string]$ToolCache,
    [switch]$AllowToolCacheOnC,
    [string]$UpdaterKey,
    # -DryRun only, for trying the updater: another tauri config merged over the build (a test copy of the app
    # with its own name and identifier, so it never touches a real install) and the address the manifest names
    # the installer at (a local server).
    [string]$TestConfig,
    [string]$TestUrlBase
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$FirstVersion = '0.0.1'
$TimestampUrl = 'http://timestamp.acs.microsoft.com'
$BetaPattern = '^v(\d+\.\d+\.\d+)-beta$'
$StablePattern = '^v(\d+\.\d+\.\d+)$'
# The fixed release whose latest.json is the Beta track's feed. Its tag matches neither pattern above.
$FeedTag = 'beta-channel'
$Placeholder = '0.0.0-dev'

function Write-Step([string]$Text) { Write-Host "==> $Text" -ForegroundColor Cyan }

# Runs a native tool; returns its stdout lines and throws with its stderr on a non-zero exit.
function Invoke-Tool([string]$Exe, [string[]]$Arguments) {
    $errPath = (New-TemporaryFile).FullName
    try {
        $out = & $Exe @Arguments 2>$errPath
        if ($LASTEXITCODE -ne 0) {
            $why = (Get-Content -Raw -LiteralPath $errPath)
            throw "$Exe $($Arguments -join ' ') exited $LASTEXITCODE`: $($why ?? '')".Trim()
        }
        return , @($out)
    }
    finally { Remove-Item -LiteralPath $errPath -Force -ErrorAction SilentlyContinue }
}

function Get-Gh([string[]]$Arguments) { Invoke-Tool 'gh' $Arguments }

# ---- settings -----------------------------------------------------------------------------------------------

$localSettings = @{}
$localPath = Join-Path (Split-Path $PSScriptRoot) 'release.local.json'
if (Test-Path -LiteralPath $localPath) { $localSettings = Get-Content -Raw -LiteralPath $localPath | ConvertFrom-Json -AsHashtable }

# The parameter, else the environment variable, else the release.local.json key, else $null.
function Resolve-Setting([string]$Value, [string]$EnvName, [string]$Key) {
    if ($Value) { return $Value }
    $fromEnv = if ($EnvName) { [Environment]::GetEnvironmentVariable($EnvName) } else { $null }
    if ($fromEnv) { return $fromEnv }
    if ($localSettings[$Key]) { return [string]$localSettings[$Key] }
    return $null
}

$Root = Resolve-Setting $Root 'PATHWAY_RELEASE_ROOT' 'scratch'
if (-not $Root) { throw 'No working folder: pass -Root, set PATHWAY_RELEASE_ROOT, or put "scratch" in release.local.json.' }
$SignCommand = Resolve-Setting $SignCommand 'PATHWAY_SIGN_COMMAND' 'signCommand'
$TargetDir = Resolve-Setting $TargetDir 'PATHWAY_TARGET_DIR' 'targetDir'
if (-not $TargetDir) { $TargetDir = Join-Path $Root 'target-release' }
$UpdaterKey = Resolve-Setting $UpdaterKey 'PATHWAY_UPDATER_KEY' 'updaterKey'
$ToolCache = Resolve-Setting $ToolCache $null 'toolCache'

# ---- tags -> versions ---------------------------------------------------------------------------------------

function Get-Releases {
    $json = (Get-Gh @('release', 'list', '-R', $AppRepo, '--limit', '1000', '--json', 'tagName,isDraft,isPrerelease,createdAt')) -join "`n"
    if (-not $json) { return , @() }
    return , @($json | ConvertFrom-Json | Where-Object { $_ })
}

function Get-LatestStable([object[]]$Releases) {
    $stable = @($Releases | Where-Object { -not $_.isDraft -and -not $_.isPrerelease -and $_.tagName -match $StablePattern })
    if ($stable.Count -eq 0) { return $null }
    return ($stable | Sort-Object { [version]$_.tagName.TrimStart('v') } -Descending | Select-Object -First 1)
}

# Orders x.y.z (a release) above x.y.z-beta, and both by number.
function Get-VersionOrder([string]$Text) {
    if ($Text -notmatch '^(\d+)\.(\d+)\.(\d+)(-beta)?$') { throw "'$Text' is not x.y.z or x.y.z-beta" }
    return '{0:D6}.{1:D6}.{2:D6}.{3}' -f [int]$Matches[1], [int]$Matches[2], [int]$Matches[3], $(if ($Matches[4]) { '0' } else { '1' })
}

function Get-NextVersion([object[]]$Releases) {
    if ($Version) {
        if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "-Version must look like 0.1.0, not '$Version'" }
        return $Version
    }
    $names = @($Releases | ForEach-Object { $_.tagName })
    $names += @(Get-Gh @('api', "repos/$AppRepo/git/matching-refs/tags/v", '--paginate', '--jq', '.[].ref') | ForEach-Object { "$_" -replace '^refs/tags/', '' })
    $top = $null
    foreach ($name in $names) {
        if ($name -notmatch '^v(\d+\.\d+\.\d+)(?:-beta)?$') { continue }
        $v = [version]$Matches[1]
        if (-not $top -or $v -gt $top) { $top = $v }
    }
    if (-not $top) { return $FirstVersion }
    return "$($top.Major).$($top.Minor).$($top.Build + 1)"
}

function Assert-BetaUnused([object[]]$Releases, [string]$Next) {
    $taken = @($Releases | Where-Object { $_.tagName -eq "v$Next-beta" } | ForEach-Object { $_.tagName })
    $taken += @(Get-Gh @('api', "repos/$AppRepo/git/matching-refs/tags/v$Next-beta", '--jq', '.[].ref') | ForEach-Object { "$_" -replace '^refs/tags/', '' } | Where-Object { $_ -eq "v$Next-beta" })
    if ($taken.Count) { throw "A beta of $Next already exists ($($taken[0])). Pass a newer -Version, or leave it out." }
}

function Get-NewestBeta([object[]]$Releases) {
    $latest = Get-LatestStable $Releases
    $floor = if ($latest) { [version]($latest.tagName.TrimStart('v')) } else { [version]'0.0.0' }
    $betas = foreach ($r in $Releases) {
        if ($r.isDraft -or $r.tagName -notmatch $BetaPattern) { continue }
        if ([version]$Matches[1] -le $floor) { continue }
        [pscustomobject]@{ Tag = $r.tagName; Version = [version]$Matches[1] }
    }
    $pick = @($betas | Sort-Object Version -Descending | Select-Object -First 1)
    if ($pick.Count -eq 0) { throw 'There is no published beta newer than the latest release. Cut one with -Lane beta first.' }
    return $pick[0].Tag
}

# The commit a release was built from, read back from its notes (a fixed line, see New-Notes).
function Get-ReleaseSha([string]$Tag) {
    $body = (Get-Gh @('release', 'view', $Tag, '-R', $AppRepo, '--json', 'body', '--jq', '.body')) -join "`n"
    if ($body -notmatch '(?m)^App commit: ([0-9a-f]{40})\s*$') { return $null }
    return $Matches[1]
}

# ---- sources ------------------------------------------------------------------------------------------------

function Sync-Repo([string]$Repo, [string]$Name) {
    $dir = Join-Path $Root "repos\$Name"
    if (-not (Test-Path -LiteralPath (Join-Path $dir '.git'))) {
        New-Item -ItemType Directory -Force (Split-Path $dir) | Out-Null
        Invoke-Tool 'git' @('clone', '--quiet', "https://github.com/$Repo.git", $dir) | Out-Null
    }
    Invoke-Tool 'git' @('-C', $dir, 'fetch', '--quiet', '--tags', '--force', 'origin', '+refs/heads/main:refs/remotes/origin/main') | Out-Null
    return $dir
}

function Get-MainHead([string]$Repo) { (Get-Gh @('api', "repos/$Repo/commits/main", '--jq', '.sha'))[0].Trim() }

function Assert-OnMain([string]$Repo, [string]$Sha) {
    try { $status = (Get-Gh @('api', "repos/$Repo/compare/main...$Sha", '--jq', '.status'))[0].Trim() }
    catch { throw "-AppSha $Sha is not a commit of $Repo." }
    if ($status -notin @('behind', 'identical')) { throw "-AppSha $Sha is not an ancestor of $Repo main." }
}

# git archive of one commit extracted to $Dest: the committed tree only, never a working copy.
function Export-Tree([string]$RepoDir, [string]$Sha, [string]$Dest) {
    if (Test-Path -LiteralPath $Dest) { Remove-Item -LiteralPath $Dest -Recurse -Force }
    New-Item -ItemType Directory -Force $Dest | Out-Null
    $zip = [IO.Path]::GetFullPath((Join-Path $Dest '..\tree.zip'))
    Invoke-Tool 'git' @('-C', $RepoDir, 'archive', '--format=zip', '-o', $zip, $Sha) | Out-Null
    Expand-Archive -LiteralPath $zip -DestinationPath $Dest -Force
    Remove-Item -LiteralPath $zip -Force
}

# Replaces the 0.0.0-dev placeholder so pathway-core, pathway and pathway-app carry the real version too.
function Set-SourceVersion([string]$Src, [string]$Stamp) {
    $manifest = Join-Path $Src 'Cargo.toml'
    $text = [IO.File]::ReadAllText($manifest)
    $count = [regex]::Matches($text, "(?m)^version = `"$([regex]::Escape($Placeholder))`"").Count
    if ($count -ne 1) { throw "Cargo.toml must hold exactly one version = `"$Placeholder`" (workspace.package), found $count." }
    $text = $text -replace "(?m)^version = `"$([regex]::Escape($Placeholder))`"", "version = `"$Stamp`""
    [IO.File]::WriteAllText($manifest, $text, [Text.UTF8Encoding]::new($false))

    $lock = Join-Path $Src 'Cargo.lock'
    $text = [IO.File]::ReadAllText($lock)
    $pattern = "(?m)^(name = `"pathway(?:-core|-app)?`"\r?\nversion = )`"$([regex]::Escape($Placeholder))`""
    $count = [regex]::Matches($text, $pattern).Count
    if ($count -ne 3) { throw "Cargo.lock must list pathway, pathway-core and pathway-app at $Placeholder, found $count." }
    $text = [regex]::Replace($text, $pattern, "`${1}`"$Stamp`"")
    [IO.File]::WriteAllText($lock, $text, [Text.UTF8Encoding]::new($false))
}

function Get-CommitTitles([string]$RepoDir, [string]$Base, [string]$Tip) {
    $range = if ($Base) { "$Base..$Tip" } else { $Tip }
    try { $lines = Invoke-Tool 'git' @('-C', $RepoDir, 'log', '--no-merges', '--max-count=60', '--format=- %s (%h)', $range) }
    catch { $lines = Invoke-Tool 'git' @('-C', $RepoDir, 'log', '--no-merges', '--max-count=30', '--format=- %s (%h)', $Tip) }
    if ($lines.Count -eq 0) { return @('- no commits') }
    return $lines
}

# ---- signing ------------------------------------------------------------------------------------------------

function Read-SignCommand {
    if (-not $SignCommand) { throw 'Signing is not set up: pass -SignCommand, set PATHWAY_SIGN_COMMAND, or put "signCommand" in release.local.json.' }
    if (-not (Test-Path -LiteralPath $SignCommand)) { throw "Signing is not set up: $SignCommand does not exist." }
    $sign = Get-Content -Raw -LiteralPath $SignCommand | ConvertFrom-Json -AsHashtable
    if ($sign -isnot [hashtable] -or $sign['cmd'] -isnot [string] -or $sign['args'] -isnot [object[]] -or @($sign['args'] | Where-Object { $_ -ceq '%1' }).Count -ne 1) {
        throw "$SignCommand must be {`"cmd`": `"<tool>`", `"args`": [..., `"%1`"]} with %1 as one argument"
    }
    if (-not (Test-Path -LiteralPath $sign['cmd'])) { throw "The sign tool $($sign['cmd']) does not exist." }
    $signArgs = [string[]]$sign['args']
    if ($signArgs -notcontains $TimestampUrl) { throw "$SignCommand must timestamp with $TimestampUrl (Azure signing certificates last three days, so an untimestamped signature expires)." }
    for ($i = 0; $i -lt $signArgs.Count - 1; $i++) {
        if (($signArgs[$i] -in @('/dlib', '/dmdf')) -and -not (Test-Path -LiteralPath $signArgs[$i + 1])) { throw "Signing needs $($signArgs[$i + 1]) (named by $SignCommand), which does not exist." }
    }
    return $sign
}

# The dlib signs through the cached Azure CLI login. Check it before a long build, never print the token.
function Get-AzTokenExpiry([string]$Resource) {
    [datetime]::Parse((Invoke-Tool 'az' @('account', 'get-access-token', '--resource', $Resource, '--query', 'expiresOn', '-o', 'tsv'))[0])
}

function Test-SignLogin {
    try {
        $expires = Get-AzTokenExpiry 'https://codesigning.azure.net'
        if ($expires -lt (Get-Date).AddMinutes(30)) { $null = Get-AzTokenExpiry 'https://management.azure.com' }
    }
    catch { throw "Signing cannot get an Azure token: $($_.Exception.Message). Run `az login` as the account that owns the signing profile, then rerun." }
    Write-Host 'signing login valid; az renews the signing token as it signs'
}

# Throws unless the file carries a trusted, timestamped Authenticode signature; returns the signer.
function Assert-Signed([string]$Path) {
    $s = Get-AuthenticodeSignature -LiteralPath $Path
    if ($s.Status -ne 'Valid') { throw "$(Split-Path $Path -Leaf) is not signed with a certificate Windows trusts: $($s.Status), $($s.StatusMessage)" }
    if (-not $s.TimeStamperCertificate) { throw "$(Split-Path $Path -Leaf) is signed without a timestamp, so it stops verifying when the certificate expires." }
    return $s.SignerCertificate.Subject
}

# Tauri's NSIS download goes to %LOCALAPPDATA%\tauri. With a tool cache set, that must be a junction to it.
function Assert-ToolCacheOffC {
    if ($AllowToolCacheOnC -or -not $ToolCache) { return }
    $dir = Join-Path $env:LOCALAPPDATA 'tauri'
    $item = Get-Item -LiteralPath $dir -Force -ErrorAction SilentlyContinue
    if ($item -and $item.LinkType -eq 'Junction' -and "$($item.Target)" -like "$ToolCache*") { return }
    throw "Tauri keeps its NSIS tools in $dir, which is not a junction to $ToolCache, so the build would write to C:. Make it a junction, or pass -AllowToolCacheOnC on a PC where C: is fine."
}

# ---- updater signature --------------------------------------------------------------------------------------

# The key id of a minisign public key or signature given as the base64 text Tauri uses for both: the 8 bytes after
# the 2-byte algorithm in the second line of the decoded text.
function Get-MinisignKeyId([string]$Base64Text) {
    $text = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($Base64Text.Trim()))
    $line = @($text -split '\r?\n' | Where-Object { $_ })[1]
    return [BitConverter]::ToString([Convert]::FromBase64String($line)[2..9])
}

function Read-UpdaterPubkey([string]$ConfigPath) {
    $conf = Get-Content -Raw -LiteralPath $ConfigPath | ConvertFrom-Json
    $key = $conf.plugins.updater.pubkey
    if (-not $key) { throw "$ConfigPath has no plugins.updater.pubkey, so the app cannot verify an update." }
    return $key
}

# Signs a file with the updater key and returns the signature (the text of the .sig file). Throws unless the key is
# the one whose public half is in the app: an update signed with another key would fail on every PC.
function New-UpdaterSignature([string]$File, [string]$Pubkey) {
    if (-not $UpdaterKey) { throw 'The updater key is not set: pass -UpdaterKey, set PATHWAY_UPDATER_KEY, or put "updaterKey" in release.local.json (docs/RELEASING.md).' }
    if (-not (Test-Path -LiteralPath $UpdaterKey)) { throw "The updater key $UpdaterKey does not exist (docs/RELEASING.md)." }
    $null = Invoke-Tool 'cargo' @('tauri', 'signer', 'sign', '-f', $UpdaterKey, '-p', '', $File)
    $sig = (Get-Content -Raw -LiteralPath "$File.sig").Trim()
    if ((Get-MinisignKeyId $sig) -ne (Get-MinisignKeyId $Pubkey)) {
        throw "$UpdaterKey is not the key of the public key in app/tauri.conf.json, so no installed Pathway would accept this update."
    }
    return $sig
}

# latest.json: what the app reads on its track. The installer's signature is over the file that is uploaded.
function New-Manifest($Plan, [string]$Notes, [string]$InstallerSig, [string]$BaseUrl) {
    $manifest = [ordered]@{
        version   = $Plan.Version
        notes     = $Notes
        pub_date  = [datetime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ')
        platforms = [ordered]@{ 'windows-x86_64' = [ordered]@{ signature = $InstallerSig; url = "$BaseUrl/$($Plan.InstallerName)" } }
    }
    return ($manifest | ConvertTo-Json -Depth 6) + "`n"
}

# Puts the new manifest in the Beta track's feed unless the feed already names a newer version (a release outranks
# the betas before it). The feed is a fixed prerelease; the first call creates it.
function Update-BetaFeed($Plan, [string]$ManifestPath) {
    $exists = $true
    try { $null = Get-Gh @('release', 'view', $FeedTag, '-R', $AppRepo) } catch { $exists = $false }
    if (-not $exists) {
        $feedNotes = 'The Beta track of the Pathway app reads latest.json from this release. It names the newest beta or release. There is nothing to install from here.'
        $null = Get-Gh @('release', 'create', $FeedTag, $ManifestPath, '-R', $AppRepo, '--prerelease', '--latest=false', '--target', $Plan.AppSha, '--title', 'Pathway beta update feed', '--notes', $feedNotes)
        return 'created'
    }
    $current = ((Get-Gh @('release', 'download', $FeedTag, '-R', $AppRepo, '-p', 'latest.json', '-O', '-')) -join "`n") | ConvertFrom-Json
    if ((Get-VersionOrder $Plan.Version) -le (Get-VersionOrder $current.version)) { return "kept $($current.version)" }
    $null = Get-Gh @('release', 'upload', $FeedTag, $ManifestPath, '-R', $AppRepo, '--clobber')
    return 'replaced'
}

# Reads a feed the way the app does and checks it names this version.
function Assert-Feed([string]$Url, [string]$Version) {
    $last = $null
    foreach ($try in 1..4) {
        try {
            # A release asset comes back as application/octet-stream, which Invoke-RestMethod does not parse.
            $file = Join-Path ([IO.Path]::GetTempPath()) "pathway-feed-$PID.json"
            Invoke-WebRequest -Uri $Url -Headers @{ 'User-Agent' = 'pathway-release' } -OutFile $file
            $feed = Get-Content -Raw -LiteralPath $file | ConvertFrom-Json
            Remove-Item -LiteralPath $file -Force
            if ($feed.version -eq $Version) { return }
            $last = "it names $($feed.version)"
        }
        catch { $last = $_.Exception.Message }
        Start-Sleep -Seconds 5
    }
    throw "The feed $Url does not name $Version ($last)."
}

# ---- notes --------------------------------------------------------------------------------------------------

function New-Notes($Plan, [string]$Titles) {
    $since = if ($Plan.Previous) { "since $($Plan.Previous)" } else { 'in the latest commits' }
    $lines = @()
    if ($Plan.Lane -eq 'beta') {
        $lines += "Beta of $($Plan.Next). Try it, then promote it with ``pwsh scripts/release.ps1 -Lane release -From $($Plan.Tag)``."
    }
    else {
        $lines += "Built from the same commit as $($Plan.PromotedFrom)."
    }
    $lines += ''
    $lines += "Install: run ``$($Plan.InstallerName)`` (per user, no administrator needed)."
    $lines += ''
    $lines += "App commit: $($Plan.AppSha)"
    $lines += ''
    $lines += "Changes $since"
    $lines += $Titles
    return ($lines -join "`n") + "`n"
}

# ---- main ---------------------------------------------------------------------------------------------------

if (($TestConfig -or $TestUrlBase) -and -not $DryRun) { throw '-TestConfig and -TestUrlBase are for -DryRun only: a published release must be the real app.' }
if ($TestConfig -and -not (Test-Path -LiteralPath $TestConfig)) { throw "-TestConfig $TestConfig does not exist." }
if ($AppSha -and $Lane -ne 'beta') { throw '-AppSha is for -Lane beta only: the release lane rebuilds the commit its beta names.' }
if ($AppSha -and $AppSha -cnotmatch '^[0-9a-f]{40}$') { throw "-AppSha must be 40 lowercase hex characters, not '$AppSha'." }
$null = Invoke-Tool 'gh' @('auth', 'status')
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { throw 'cargo is not on PATH.' }
$null = Invoke-Tool 'cargo' @('tauri', '--version')
if ($env:TEMP -like 'C:*' -or $env:TMP -like 'C:*') { throw "TEMP is on C: ($env:TEMP). Point TEMP and TMP at another drive first." }
Assert-ToolCacheOffC
$sign = Read-SignCommand
Test-SignLogin

Write-Step 'Reading releases'
$releases = [object[]](Get-Releases)
$plan = [ordered]@{ Lane = $Lane; Previous = $null; PromotedFrom = $null }
$latestStable = Get-LatestStable $releases

if ($Lane -eq 'beta') {
    $next = Get-NextVersion $releases
    Assert-BetaUnused $releases $next
    $plan.Next = $next
    $plan.Version = "$next-beta"
    if ($AppSha) { Assert-OnMain $AppRepo $AppSha }
    $plan.AppSha = if ($AppSha) { $AppSha } else { Get-MainHead $AppRepo }
}
else {
    $from = if ($From) { $From } else { Get-NewestBeta $releases }
    if ($from -notmatch $BetaPattern) { throw "-From must be a beta tag like v0.0.1-beta, not '$from'" }
    $plan.Next = $Matches[1]
    $plan.Version = $Matches[1]
    $plan.PromotedFrom = $from
    $sha = Get-ReleaseSha $from
    if (-not $sha) { throw "The notes of $from do not list the app commit (line 'App commit:'), so it cannot be promoted." }
    $tagSha = (Get-Gh @('api', "repos/$AppRepo/git/ref/tags/$from", '--jq', '.object.sha'))[0].Trim()
    if ($tagSha -ne $sha) { throw "Tag $from points at $tagSha but its notes say the app commit is $sha." }
    $plan.AppSha = $sha
    if (@($releases | Where-Object { $_.tagName -eq "v$($plan.Version)" }).Count) { throw "Release v$($plan.Version) already exists. Delete it on GitHub first if it must be redone." }
}
$plan.Tag = "v$($plan.Version)"
$plan.InstallerName = "Pathway_$($plan.Version)_x64-setup.exe"
Write-Host "$Lane $($plan.Version): app $($plan.AppSha.Substring(0, 12))"

$out = Join-Path $Root $plan.Version
New-Item -ItemType Directory -Force $out | Out-Null
$work = Join-Path $Root "work\$($plan.Version)"
New-Item -ItemType Directory -Force $work | Out-Null

try {
    Write-Step 'Fetching sources'
    $repoDir = Sync-Repo $AppRepo 'pathway-app'
    $src = Join-Path $work 'app-src'
    Export-Tree $repoDir $plan.AppSha $src
    Set-SourceVersion $src $plan.Version

    # The updater key must exist and be the app's key before a build that takes minutes.
    $pubkey = Read-UpdaterPubkey (Join-Path $src 'app\tauri.conf.json')
    $probe = Join-Path $work 'key-probe.txt'
    Set-Content -LiteralPath $probe -Value 'probe' -Encoding ascii
    $null = New-UpdaterSignature $probe $pubkey
    Remove-Item -LiteralPath $probe, "$probe.sig" -Force

    # Commit titles since the last release this lane's readers know: the newest published version release for a
    # beta, the latest stable one for a release. The feed release is not a base for the notes.
    $newest = @($releases | Where-Object { -not $_.isDraft -and ($_.tagName -match $BetaPattern -or $_.tagName -match $StablePattern) } | Sort-Object createdAt -Descending | Select-Object -First 1)
    $baseTag = if ($Lane -eq 'release') { if ($latestStable) { $latestStable.tagName } else { $null } }
    elseif ($newest.Count) { $newest[0].tagName }
    else { $null }
    $baseSha = if ($baseTag) { Get-ReleaseSha $baseTag } else { $null }
    $plan.Previous = if ($baseSha) { $baseTag } else { $null }
    $titles = (Get-CommitTitles $repoDir $baseSha $plan.AppSha) -join "`n"

    Write-Step "Building the app $($plan.Version) (NSIS, signed)"
    $versionConfig = Join-Path $work 'version.json'
    @{ version = $plan.Version } | ConvertTo-Json | Set-Content -LiteralPath $versionConfig -Encoding utf8NoBOM
    $signConfig = Join-Path $work 'sign.json'
    @{ bundle = @{ windows = @{ signCommand = @{ cmd = $sign['cmd']; args = $sign['args'] } } } } | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $signConfig -Encoding utf8NoBOM
    $bundleDir = Join-Path $TargetDir 'release\bundle\nsis'
    if (Test-Path -LiteralPath $bundleDir) { Remove-Item -LiteralPath $bundleDir -Recurse -Force }
    $log = Join-Path $out 'build.log'
    $previousTarget = $env:CARGO_TARGET_DIR
    $env:CARGO_TARGET_DIR = $TargetDir
    Push-Location (Join-Path $src 'app')
    try {
        $configs = @('--config', $versionConfig, '--config', $signConfig)
        if ($TestConfig) { $configs += @('--config', (Resolve-Path -LiteralPath $TestConfig).Path) }
        & cargo tauri build --ci --bundles nsis @configs -- --locked 2>&1 | Tee-Object -FilePath $log | ForEach-Object { "$_" }
        if ($LASTEXITCODE -ne 0) { throw "cargo tauri build failed ($LASTEXITCODE); see $log. If the log mentions signing, the signature is the reason." }
    }
    finally {
        Pop-Location
        $env:CARGO_TARGET_DIR = $previousTarget
    }
    # Named <product>_<version>_x64-setup.exe: Pathway_..., or a test copy's own name.
    $found = @(Get-ChildItem -LiteralPath $bundleDir -Filter "*_$($plan.Version)_x64-setup.exe" -File -ErrorAction SilentlyContinue)
    if ($found.Count -ne 1) { throw "The build did not produce one installer for $($plan.Version) in $bundleDir." }
    $plan.InstallerName = $found[0].Name
    if (-not $TestConfig -and $plan.InstallerName -ne "Pathway_$($plan.Version)_x64-setup.exe") { throw "The installer is named $($plan.InstallerName), not Pathway_$($plan.Version)_x64-setup.exe." }
    $installer = Join-Path $out $plan.InstallerName
    Copy-Item -LiteralPath $found[0].FullName -Destination $installer -Force

    Write-Step 'Verifying the signature'
    $installerSigner = Assert-Signed $installer
    Write-Host "$($plan.InstallerName) signed by $installerSigner"

    # The updater signature covers the installer as it is now, after the Authenticode signature: signing it any
    # earlier makes every update fail verification.
    Write-Step 'Signing for the updater'
    $installerSig = New-UpdaterSignature $installer $pubkey
    Write-Host "signed $($plan.InstallerName) with key $(Get-MinisignKeyId $pubkey)"

    $sums = Join-Path $out 'SHA256SUMS.txt'
    Set-Content -LiteralPath $sums -Value "$((Get-FileHash -Algorithm SHA256 -LiteralPath $installer).Hash.ToLower())  $($plan.InstallerName)" -Encoding utf8NoBOM

    $notes = Join-Path $out 'notes.md'
    $notesText = New-Notes ([pscustomobject]$plan) $titles
    Set-Content -LiteralPath $notes -Value $notesText -Encoding utf8NoBOM -NoNewline

    $manifestPath = Join-Path $out 'latest.json'
    $baseUrl = if ($TestUrlBase) { $TestUrlBase.TrimEnd('/') } else { "https://github.com/$AppRepo/releases/download/$($plan.Tag)" }
    Set-Content -LiteralPath $manifestPath -Value (New-Manifest ([pscustomobject]$plan) $notesText $installerSig $baseUrl) -Encoding utf8NoBOM -NoNewline

    if ($DryRun) {
        Write-Step "Dry run done; nothing published. Files are in $out"
        Get-ChildItem -LiteralPath $out | Select-Object Name, Length | Format-Table -AutoSize | Out-Host
        return
    }

    Write-Step "Creating draft $($plan.Tag) on $AppRepo"
    $create = @('release', 'create', $plan.Tag, $installer, $sums, $manifestPath, '-R', $AppRepo, '--draft', '--target', $plan.AppSha, '--title', "Pathway $($plan.Version)", '--notes-file', $notes)
    if ($Lane -eq 'beta') { $create += '--prerelease' }
    $null = Get-Gh $create

    $draftQuery = 'query($owner:String!,$name:String!){repository(owner:$owner,name:$name){releases(first:30,orderBy:{field:CREATED_AT,direction:DESC}){nodes{tagName isDraft databaseId releaseAssets(first:20){nodes{name}}}}}}'
    $repoOwner, $repoName = $AppRepo -split '/', 2
    $draft = $null
    foreach ($try in 1..12) {
        $listed = ((Get-Gh @('api', 'graphql', '-f', "owner=$repoOwner", '-f', "name=$repoName", '-f', "query=$draftQuery")) -join "`n") | ConvertFrom-Json
        $draft = $listed.data.repository.releases.nodes | Where-Object { $_.tagName -eq $plan.Tag -and $_.isDraft } | Select-Object -First 1
        if ($draft) { break }
        Start-Sleep -Seconds 10
    }
    if (-not $draft) { throw "The draft $($plan.Tag) is not on $AppRepo 120 seconds after creating it." }
    $names = @($draft.releaseAssets.nodes | ForEach-Object name)
    foreach ($want in @($plan.InstallerName, 'SHA256SUMS.txt', 'latest.json')) {
        if ($want -notin $names) { throw "The draft is missing $want; it stays a draft for inspection." }
    }

    Write-Step "Publishing $($plan.Tag)"
    $latest = if ($Lane -eq 'release') { 'true' } else { 'false' }
    $null = Get-Gh @('api', '-X', 'PATCH', "repos/$AppRepo/releases/$($draft.databaseId)", '-F', 'draft=false', '-f', "make_latest=$latest")

    Write-Step 'Downloading it back'
    $back = Join-Path $out 'downloaded'
    if (Test-Path -LiteralPath $back) { Remove-Item -LiteralPath $back -Recurse -Force }
    try {
        $null = Get-Gh @('release', 'download', $plan.Tag, '-R', $AppRepo, '-D', $back)
        $tagSha = (Get-Gh @('api', "repos/$AppRepo/git/ref/tags/$($plan.Tag)", '--jq', '.object.sha'))[0].Trim()
        if ($tagSha -ne $plan.AppSha) { throw "Tag $($plan.Tag) points at $tagSha, not the built commit $($plan.AppSha)." }
        foreach ($line in (Get-Content -LiteralPath (Join-Path $back 'SHA256SUMS.txt'))) {
            $hash, $name = $line -split '\s+', 2
            $got = (Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $back $name)).Hash.ToLower()
            if ($got -ne $hash) { throw "$name downloaded with SHA-256 $got, not $hash." }
        }
        $downloadedSigner = Assert-Signed (Join-Path $back $plan.InstallerName)
        Write-Host "downloaded installer signed by $downloadedSigner"
        $downloaded = Get-Content -Raw -LiteralPath (Join-Path $back 'latest.json') | ConvertFrom-Json
        if ($downloaded.version -ne $plan.Version -or $downloaded.platforms.'windows-x86_64'.url -notlike "*/$($plan.InstallerName)") {
            throw "The downloaded latest.json does not name $($plan.Version) and $($plan.InstallerName)."
        }
    }
    catch {
        $null = Get-Gh @('api', '-X', 'PATCH', "repos/$AppRepo/releases/$($draft.databaseId)", '-F', 'draft=true')
        throw "Published $($plan.Tag), but checking it after download failed, so it is a draft again: $($_.Exception.Message)"
    }

    Write-Step "Updating the Beta feed ($FeedTag)"
    Write-Host "beta feed: $(Update-BetaFeed ([pscustomobject]$plan) $manifestPath)"
    if ($Lane -eq 'release') { Assert-Feed "https://github.com/$AppRepo/releases/latest/download/latest.json" $plan.Version }
    $feedNow = ((Get-Gh @('release', 'download', $FeedTag, '-R', $AppRepo, '-p', 'latest.json', '-O', '-')) -join "`n") | ConvertFrom-Json
    Write-Host "beta feed names $($feedNow.version)"

    Write-Step 'Done'
    Write-Host "https://github.com/$AppRepo/releases/tag/$($plan.Tag)"
    if ($Lane -eq 'beta') { Write-Host "Promote: pwsh scripts/release.ps1 -Lane release -From $($plan.Tag)" }
}
finally {
    if (Test-Path -LiteralPath $work) { Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue }
}
