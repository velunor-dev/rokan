$ErrorActionPreference = 'Stop'
@RUN@
[Console]::Out.WriteLine("rokan-agent @TOKEN@ uninstall $(Run 'C:\Program Files\Rokan Agent\rokan-agent.exe' 'uninstall')")
exit 0
