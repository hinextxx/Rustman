// Generate the app icon and the matching Finder artwork with system fonts.
import AppKit

let output = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
let iconset = output.appendingPathComponent("Rustman.iconset")
try FileManager.default.createDirectory(at: iconset, withIntermediateDirectories: true)

func png(_ url: URL, width: Int, height: Int, scale: CGFloat, draw: () -> Void) throws {
    let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(CGFloat(width) * scale),
        pixelsHigh: Int(CGFloat(height) * scale), bitsPerSample: 8, samplesPerPixel: 4,
        hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    let context = NSGraphicsContext(bitmapImageRep: bitmap)!
    NSGraphicsContext.current = context
    context.cgContext.scaleBy(x: scale, y: scale)
    draw()
    NSGraphicsContext.restoreGraphicsState()
    try bitmap.representation(using: .png, properties: [:])!.write(to: url)
}

let indigo = NSColor(srgbRed: 0.27, green: 0.22, blue: 0.78, alpha: 1)
let violet = NSColor(srgbRed: 0.55, green: 0.42, blue: 1, alpha: 1)
let mint = NSColor(srgbRed: 0.40, green: 1, blue: 0.86, alpha: 1)

func icon() {
    let tile = NSBezierPath(roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824),
                            xRadius: 188, yRadius: 188)
    NSGraphicsContext.saveGraphicsState()
    let shadow = NSShadow()
    shadow.shadowColor = NSColor.black.withAlphaComponent(0.26)
    shadow.shadowBlurRadius = 25
    shadow.shadowOffset = NSSize(width: 0, height: -14)
    shadow.set()
    indigo.setFill()
    tile.fill()
    NSGraphicsContext.restoreGraphicsState()
    NSGradient(starting: violet, ending: indigo)!.draw(in: tile, angle: -65)
    let path = NSBezierPath()
    path.move(to: NSPoint(x: 340, y: 316))
    path.line(to: NSPoint(x: 340, y: 723))
    path.line(to: NSPoint(x: 545, y: 723))
    path.curve(to: NSPoint(x: 545, y: 477), controlPoint1: NSPoint(x: 735, y: 723),
               controlPoint2: NSPoint(x: 735, y: 477))
    path.line(to: NSPoint(x: 490, y: 477))
    path.line(to: NSPoint(x: 675, y: 292))
    path.lineWidth = 92
    path.lineJoinStyle = .round
    path.lineCapStyle = .round
    NSColor.white.setStroke()
    path.stroke()
    mint.setFill()
    NSBezierPath(ovalIn: NSRect(x: 264, y: 226, width: 152, height: 152)).fill()
}

for points in [16, 32, 128, 256, 512] {
    for factor in [1, 2] {
        let name = "icon_\(points)x\(points)" + (factor == 2 ? "@2x" : "") + ".png"
        try png(iconset.appendingPathComponent(name), width: 1024, height: 1024,
                scale: CGFloat(points * factor) / 1024, draw: icon)
    }
}

func background() {
    let area = NSRect(x: 0, y: 0, width: 640, height: 360)
    let pale = NSColor(srgbRed: 0.92, green: 0.93, blue: 1, alpha: 1)
    NSGradient(starting: .white, ending: pale)!.draw(in: area, angle: -90)
    func centered(_ text: String, y: CGFloat, font: NSFont, color: NSColor) {
        let style: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: color]
        let label = NSAttributedString(string: text, attributes: style)
        label.draw(at: NSPoint(x: (area.width - label.size().width) / 2, y: y))
    }
    centered("Rustman", y: 282, font: .systemFont(ofSize: 30, weight: .bold),
             color: NSColor(srgbRed: 0.14, green: 0.13, blue: 0.31, alpha: 1))
    centered("Drag Rustman to Applications", y: 250,
             font: .systemFont(ofSize: 16, weight: .medium), color: .darkGray)
    let arrow = NSBezierPath()
    arrow.move(to: NSPoint(x: 282, y: 151))
    arrow.line(to: NSPoint(x: 358, y: 151))
    arrow.move(to: NSPoint(x: 340, y: 169))
    arrow.line(to: NSPoint(x: 358, y: 151))
    arrow.line(to: NSPoint(x: 340, y: 133))
    arrow.lineCapStyle = .round
    arrow.lineJoinStyle = .round
    arrow.lineWidth = 6
    indigo.setStroke()
    arrow.stroke()
}
for factor in [1, 2] {
    let name = factor == 1 ? "Install.png" : "Install@2x.png"
    try png(output.appendingPathComponent(name), width: 640, height: 360,
            scale: CGFloat(factor), draw: background)
}
