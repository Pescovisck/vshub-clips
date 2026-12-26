# A window with the words of THE FINALS' main menu, to try the recording check on:
#   powershell -File devtest/mockmenu.ps1 [-Black] [-Other] [-Tone] [-Seconds 40]
#   hud-replay check powershell.exe <folder>
# It never takes the focus. -Black: nothing on it. -Other: text that isn't the menu's.
# -Tone: a very quiet tone, so there's sound to record.
param([switch]$Black, [switch]$Other, [switch]$Tone, [int]$Seconds = 40)
Add-Type -ReferencedAssemblies System.Windows.Forms, System.Drawing -TypeDefinition @"
public class QuietForm : System.Windows.Forms.Form {
    public QuietForm() { DoubleBuffered = true; }
    protected override bool ShowWithoutActivation { get { return true; } }
}
"@
$form = New-Object QuietForm
$form.Text = "MockMenu"
$form.FormBorderStyle = 'None'
$form.StartPosition = 'Manual'
$form.Location = New-Object Drawing.Point(0, 0)
$form.Size = New-Object Drawing.Size(1280, 720)
$form.BackColor = if ($Black) { [Drawing.Color]::Black } else { [Drawing.Color]::FromArgb(35, 45, 55) }
$sw = [Diagnostics.Stopwatch]::StartNew()
$font = New-Object Drawing.Font("Segoe UI", 18, [Drawing.FontStyle]::Bold)
$words = if ($Other) { "SOME", "WORDS", "NOT", "FROM", "THE", "GAME" } else { "HOME", "MODES", "CONTESTANTS", "EQUIPMENT", "SPONSOR", "STORE" }
$form.Add_Paint({
    param($s, $e)
    if ($Black) { return }
    $x = 40
    foreach ($w in $words) { $e.Graphics.DrawString($w, $font, [Drawing.Brushes]::White, $x, 30); $x += 205 }
    # Something moving, so there are always new pictures.
    $e.Graphics.FillRectangle([Drawing.Brushes]::SlateGray, [int](($sw.Elapsed.TotalSeconds * 300) % 1280), 400, 80, 80)
})
$timer = New-Object Windows.Forms.Timer
$timer.Interval = 30
$timer.Add_Tick({ if ($sw.Elapsed.TotalSeconds -gt $Seconds) { $form.Close() } else { $form.Invalidate() } })
$timer.Start()
if ($Tone) {
    # One second of 440 Hz at 2% of full volume, looped.
    $n = 48000; $ms = New-Object IO.MemoryStream; $b = New-Object IO.BinaryWriter $ms
    $b.Write([Text.Encoding]::ASCII.GetBytes("RIFF")); $b.Write([int](36 + $n * 2)); $b.Write([Text.Encoding]::ASCII.GetBytes("WAVEfmt "))
    $b.Write([int]16); $b.Write([int16]1); $b.Write([int16]1); $b.Write([int]$n); $b.Write([int]($n * 2)); $b.Write([int16]2); $b.Write([int16]16)
    $b.Write([Text.Encoding]::ASCII.GetBytes("data")); $b.Write([int]($n * 2))
    for ($i = 0; $i -lt $n; $i++) { $b.Write([int16](655 * [Math]::Sin(2 * [Math]::PI * 440 * $i / $n))) }
    $ms.Position = 0
    $player = New-Object Media.SoundPlayer $ms
    $player.PlayLooping()
}
[Windows.Forms.Application]::Run($form)
