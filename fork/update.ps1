# Подтягивает новый официальный релиз Smooth в форк и выпускает версию форка.
#   update.ps1            слить последний релиз fursonek/smooth, если он новее, и выпустить версию
#   update.ps1 -Release   выпустить версию из того, что уже закоммичено в ветке custom
# Собирает GitHub Actions (release.yml по тегу). Smooth потом сам предложит обновиться.
param([switch]$Release)
$ErrorActionPreference = 'Stop'
$upstream = 'fursonek/smooth'
$branch = 'custom'
Set-Location (Split-Path $PSScriptRoot)

function Stop-With($text) { Write-Host $text -ForegroundColor Red; exit 1 }
function Invoke-Git { & git @args; if ($LASTEXITCODE) { Stop-With "git $args : ошибка $LASTEXITCODE" } }
function Edit-Text($file, [scriptblock]$change) {
    $path = Join-Path (Get-Location) $file
    $utf8 = New-Object Text.UTF8Encoding $false
    [IO.File]::WriteAllText($path, (& $change ([IO.File]::ReadAllText($path, $utf8))), $utf8)
}

if (git status --porcelain) { Stop-With 'Есть незакоммиченные изменения. Сначала закоммить или убери их.' }
if (-not (git remote | Where-Object { $_ -eq 'upstream' })) { Invoke-Git remote add upstream "https://github.com/$upstream" }
Invoke-Git switch -q $branch
Invoke-Git pull -q --ff-only origin $branch
Invoke-Git fetch -q --tags upstream
$tag = gh api "repos/$upstream/releases/latest" --jq .tag_name
if ($LASTEXITCODE -or $tag -notmatch '^v(\d+)\.(\d+)\.(\d+)$') { Stop-With "Не понял последний релиз: $tag" }
$major, $minor, $patch = [int]$Matches[1], [int]$Matches[2], [int]$Matches[3]

git merge-base --is-ancestor $tag HEAD
$have = $LASTEXITCODE -eq 0
if ($have -and -not $Release) { Write-Host "Уже на последней версии: $tag"; exit 0 }

if (-not $have) {
    Write-Host "Сливаю $tag"
    git merge --no-ff --no-commit $tag
    # Номер версии и список изменений пишутся ниже заново, поэтому тут всегда берём их вариант.
    $own = 'Cargo.toml', 'Cargo.lock', 'CHANGELOG.md'
    $clash = @(git diff --name-only --diff-filter=U)
    $rest = @($clash | Where-Object { $_ -notin $own })
    if ($rest) {
        git merge --abort
        Stop-With "Конфликты, нужно слить руками (git merge $tag):`n$($rest -join "`n")"
    }
    # Чужие только спорные строки: в остальном файле есть и наше, например возможности windows для батареек.
    foreach ($f in $clash) {
        Edit-Text $f { param($t) $t -replace '(?ms)^<<<<<<< .*?^=======\r?\n(.*?)^>>>>>>> [^\n]*\n', '$1' }
        Invoke-Git add $f
    }
}

# 0.6.0 -> 0.6.101, 0.6.102...; 0.6.1 -> 0.6.201. Всегда растёт и не совпадает с официальными номерами.
$base = ($patch + 1) * 100
$used = @(git tag --list "v$major.$minor.*" | ForEach-Object { [int]($_ -split '\.')[2] } | Where-Object { $_ -gt $base -and $_ -lt $base + 100 })
$next = if ($used) { ($used | Measure-Object -Maximum).Maximum + 1 } else { $base + 1 }
$version = "$major.$minor.$next"

Edit-Text 'Cargo.toml' { param($t) ([regex]'(?m)^version = "[^"]+"').Replace($t, "version = `"$version`"", 1) }
Edit-Text 'Cargo.lock' { param($t) $t -replace '(name = "smooth-[a-z]+"\r?\nversion = ")[^"]+', "`${1}$version" }
$notes = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'NOTES.md')).Replace("`r", '').Trim()
Edit-Text 'CHANGELOG.md' {
    param($t)
    $theirs = [regex]::Match($t, "(?ms)^## $major\.$minor\.$patch\s*\n(.*?)(?=^## |\z)").Groups[1].Value.Trim()
    ([regex]'(?m)^## ').Replace($t, "## $version`n`nSmooth $major.$minor.$patch`n`n$notes`n`n$theirs`n`n## ".Replace('$', '$$'), 1)
}
Invoke-Git add Cargo.toml Cargo.lock CHANGELOG.md
Invoke-Git commit -q -m "Version $version (Smooth $major.$minor.$patch)"
Invoke-Git tag "v$version"
git push --atomic origin $branch "v$version"
if ($LASTEXITCODE) {
    Stop-With "Не отправилось. Если GitHub жалуется на workflow scope: gh auth refresh -s workflow, потом git push --atomic origin $branch v$version"
}
Write-Host "Отправлено: v$version. Сборка: gh run list --repo (твой форк) --workflow release" -ForegroundColor Green
