# One-command release for The Void.
#
# Usage:  .\scripts\release.ps1 <patch|minor|major|X.Y.Z>
# Example: .\scripts\release.ps1 0.2.0
#
# What it does: bumps the workspace version in Cargo.toml, commits, tags
# v<X.Y.Z>, then pushes main, main:deploy (VPS auto-redeploys within ~2 min)
# and the tag (GitHub builds installer assets; the VPS mirrors them to
# https://void.devcrafthouse.com/downloads/ within ~5 min of the release
# appearing). Older clients then show the "Update ready" banner.
#
# Requirements: clean working tree, checked out on main, git credentials that
# can push to Banehub/wj-void.

param(
    [Parameter(Mandatory = $true)][string]$Version
)

$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')

if ((git status --porcelain) -ne '') {
    throw 'working tree is not clean — commit or stash your changes first'
}
$branch = (git rev-parse --abbrev-ref HEAD).Trim()
if ($branch -ne 'main') {
    throw "releases must be cut from main (currently on '$branch')"
}

$cargoPath = Join-Path (Get-Location) 'Cargo.toml'
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
$text = [System.IO.File]::ReadAllText($cargoPath, $utf8NoBom)
if ($text -notmatch '(?m)^version = "([^"]+)"') {
    throw 'could not find a workspace version line in Cargo.toml'
}
$current = $Matches[1]

switch ($Version) {
    'patch' {
        $a, $b, $c = $current.Split('.') | ForEach-Object { [int]$_ }
        $new = "$a.$b.$($c + 1)"
    }
    'minor' {
        $a, $b, $_ = $current.Split('.') | ForEach-Object { [int]$_ }
        $new = "$a.$($b + 1).0"
    }
    'major' {
        $a, $_, $_ = $current.Split('.') | ForEach-Object { [int]$_ }
        $new = "$($a + 1).0.0"
    }
    default { $new = $Version.TrimStart('v') }
}
if ($new -notmatch '^\d+\.\d+\.\d+$') {
    throw "'$Version' is not patch/minor/major or a X.Y.Z version"
}

git rev-parse -q --verify "refs/tags/v$new" | Out-Null
if ($LASTEXITCODE -eq 0) {
    throw "tag v$new already exists — pick another version"
}

$newText = $text -replace '(?m)^version = "[^"]+"', ('version = "{0}"' -f $new)
[System.IO.File]::WriteAllText($cargoPath, $newText, $utf8NoBom)

# Refresh Cargo.lock so the committed lock matches the new version (best
# effort: a stale lock never breaks CI or release builds, they re-resolve).
try { cargo metadata --format-version 1 --offline | Out-Null } catch { }

git add Cargo.toml
if ((git status --porcelain) -match 'Cargo\.lock') { git add Cargo.lock }
git commit -m "release v$new" | Out-Null
git tag "v$new"

git push origin main
git push origin main:deploy
git push origin "v$new"

Write-Host ""
Write-Host "Released v$new:" -ForegroundColor Green
Write-Host "  - VPS server redeploys within ~2 min; clients then show the update banner"
Write-Host "  - Installers build in ~5-15 min and appear at https://void.devcrafthouse.com/downloads/"