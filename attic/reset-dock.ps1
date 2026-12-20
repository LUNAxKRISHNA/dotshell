# Restores the dock order to Arke, Edge, VS Code (run from a normal PowerShell, outside the Claude app).
$f = Join-Path $env:APPDATA 'dotshell\dock.txt'
$lines = @(
  '# dotshell dock: one program path per line, in order'
  'c:\users\krishna\appdata\local\programs\arke\arke.exe'
  'c:\program files (x86)\microsoft\edge\application\msedge.exe'
  'c:\users\krishna\appdata\local\programs\microsoft vs code\code.exe'
)
[IO.File]::WriteAllLines($f, $lines)
Get-Content $f
