# Rebuild the owned vector mark as PNG-backed Windows ICO frames. Build-only GDI+.
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing
$dictaFrames = [Collections.Generic.List[byte[]]]::new()
$dictaSizes = @(16,24,32,48,64,128,256)
foreach ($dictaSize in $dictaSizes) {
    $dictaBitmap = [Drawing.Bitmap]::new($dictaSize,$dictaSize)
    $dictaGraphics = [Drawing.Graphics]::FromImage($dictaBitmap)
    $dictaGraphics.SmoothingMode = 'AntiAlias'
    $dictaGraphics.ScaleTransform($dictaSize/64.0,$dictaSize/64.0)
    $dictaPath = [Drawing.Drawing2D.GraphicsPath]::new()
    foreach ($dictaCorner in @(@(1,1,180),@(31,1,270),@(31,31,0),@(1,31,90))) { $dictaPath.AddArc($dictaCorner[0],$dictaCorner[1],32,32,$dictaCorner[2],90) }
    $dictaPath.CloseFigure()
    $dictaGradient=[Drawing.Drawing2D.LinearGradientBrush]::new([Drawing.RectangleF]::new(1,1,62,62),[Drawing.Color]::FromArgb(37,39,50),[Drawing.Color]::FromArgb(14,15,21),90.0)
    $dictaGraphics.FillPath($dictaGradient,$dictaPath)
    $dictaRim=[Drawing.Pen]::new([Drawing.Color]::FromArgb(56,59,72),0.7)
    $dictaGraphics.DrawPath($dictaRim,$dictaPath)
    $dictaCapsule=[Drawing.Drawing2D.GraphicsPath]::new()
    $dictaCapsule.AddArc(7,22,20,20,90,180);$dictaCapsule.AddArc(37,22,20,20,270,180);$dictaCapsule.CloseFigure()
    $dictaFill=[Drawing.SolidBrush]::new([Drawing.Color]::FromArgb(17,19,27))
    $dictaGraphics.FillPath($dictaFill,$dictaCapsule);$dictaGraphics.DrawPath($dictaRim,$dictaCapsule)
    for ($dictaRadius=10;$dictaRadius -ge 4;$dictaRadius--) {
        $dictaGlow=[Drawing.SolidBrush]::new([Drawing.Color]::FromArgb(10,155,174,244))
        $dictaGraphics.FillEllipse($dictaGlow,18-$dictaRadius,32-$dictaRadius,2*$dictaRadius,2*$dictaRadius);$dictaGlow.Dispose()
    }
    $dictaPearl=[Drawing.SolidBrush]::new([Drawing.Color]::FromArgb(231,241,255))
    $dictaGraphics.FillEllipse($dictaPearl,15,29,6,6)
    $dictaWave=[Drawing.Pen]::new([Drawing.Color]::FromArgb(213,221,239),1.8);$dictaWave.StartCap='Round';$dictaWave.EndCap='Round'
    $dictaHeights=@(5,10,16,12,7)
    for($dictaIndex=0;$dictaIndex -lt 5;$dictaIndex++) {$dictaX=30+4.5*$dictaIndex;$dictaHalf=$dictaHeights[$dictaIndex]/2.0;$dictaGraphics.DrawLine($dictaWave,$dictaX,32-$dictaHalf,$dictaX,32+$dictaHalf)}
    $dictaStream=[IO.MemoryStream]::new();$dictaBitmap.Save($dictaStream,[Drawing.Imaging.ImageFormat]::Png);$dictaFrames.Add($dictaStream.ToArray())
    foreach($dictaResource in @($dictaWave,$dictaPearl,$dictaFill,$dictaCapsule,$dictaRim,$dictaGradient,$dictaPath,$dictaGraphics,$dictaBitmap,$dictaStream)) {$dictaResource.Dispose()}
}
$dictaOutput=Join-Path (Split-Path $PSScriptRoot -Parent) 'assets/dicta.ico'
$dictaFile=[IO.File]::Create($dictaOutput);$dictaWriter=[IO.BinaryWriter]::new($dictaFile)
$dictaWriter.Write([uint16]0);$dictaWriter.Write([uint16]1);$dictaWriter.Write([uint16]$dictaFrames.Count)
$dictaOffset=6+16*$dictaFrames.Count
for($dictaIndex=0;$dictaIndex -lt $dictaFrames.Count;$dictaIndex++) {
    $dictaDimension=if($dictaSizes[$dictaIndex] -eq 256){0}else{$dictaSizes[$dictaIndex]}
    $dictaWriter.Write([byte]$dictaDimension);$dictaWriter.Write([byte]$dictaDimension);$dictaWriter.Write([uint16]0);$dictaWriter.Write([uint16]1);$dictaWriter.Write([uint16]32)
    $dictaWriter.Write([uint32]$dictaFrames[$dictaIndex].Length);$dictaWriter.Write([uint32]$dictaOffset);$dictaOffset+=$dictaFrames[$dictaIndex].Length
}
foreach($dictaFrame in $dictaFrames){$dictaWriter.Write($dictaFrame)}
$dictaWriter.Dispose();$dictaFile.Dispose()
