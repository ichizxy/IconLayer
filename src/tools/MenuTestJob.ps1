#requires -Version 5.1

function Assert-RegularPath([string] $path, [bool] $directory) {
    if ($path -notmatch '^[A-Za-z]:\\' -or [IO.Path]::GetFullPath($path) -ne $path) {
        throw 'invalid_path'
    }
    while ($path) {
        $attributes = [IO.File]::GetAttributes($path)
        if (($attributes -band [IO.FileAttributes]::ReparsePoint) -or
            [bool]($attributes -band [IO.FileAttributes]::Directory) -ne $directory) {
            throw 'unexpected_file_type'
        }
        $directory = $true
        $path = [IO.Path]::GetDirectoryName($path)
    }
}

function Get-TestBinary($target) {
    $lines = & cargo.exe test --no-run --message-format=json --manifest-path src/Cargo.toml --target-dir target --locked --offline -p icon-layer --bin icon-layer 2>$null
    if ($LASTEXITCODE -ne 0) { throw 'build_failed' }
    $candidates = @(foreach ($line in $lines) {
        if ($line -notmatch '"compiler-artifact"') { continue }
        $artifact = ConvertFrom-Json -InputObject $line
        if ($artifact.reason -ceq 'compiler-artifact' -and $artifact.profile.test -and
            $artifact.target.name -ceq 'icon-layer' -and $artifact.target.kind -ccontains 'bin') {
            $artifact.executable
        }
    })
    if ($candidates.Count -ne 1) { throw 'ambiguous_binary' }
    $exe = $candidates[0]
    if ([IO.Path]::GetDirectoryName($exe) -ne "$target\debug\deps" -or
        [IO.Path]::GetFileName($exe) -cnotmatch '^icon_layer-[0-9a-f]+\.exe$') {
        throw 'unexpected_binary'
    }
    Assert-RegularPath $exe $false
    return $exe
}

function Initialize-ArchiveJob($cwd) {
    # Import only the existing job factory; the portable runner has its own entry point.
    $source = [IO.File]::ReadAllText("$PSScriptRoot\Test-IconLayer.ps1")
    $tokens = $errors = $null
    $ast = [Management.Automation.Language.Parser]::ParseInput($source, [ref]$tokens, [ref]$errors)
    $definitions = @($ast.FindAll({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
            $node.Name -ceq 'Initialize-JobRunner'
    }, $false))
    if ($errors.Count -or $definitions.Count -ne 1) { throw 'missing_job_factory' }
    $tempDir = $cwd
    . ($definitions[0].Body.GetScriptBlock())
}
