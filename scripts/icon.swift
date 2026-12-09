// Draws the OpenLabelr app icon (1024x1024 PNG) with CoreGraphics only.
// Usage: swift scripts/icon.swift <out.png>
import Foundation
import CoreGraphics
import ImageIO
import UniformTypeIdentifiers

guard CommandLine.arguments.count > 1 else {
    FileHandle.standardError.write("usage: swift scripts/icon.swift <out.png>\n".data(using: .utf8)!)
    exit(1)
}
let outPath = CommandLine.arguments[1]
let size = 1024
let cs = CGColorSpaceCreateDeviceRGB()
guard let ctx = CGContext(data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 0,
                          space: cs, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else {
    fatalError("no context")
}

func rgb(_ r: CGFloat, _ g: CGFloat, _ b: CGFloat, _ a: CGFloat = 1) -> CGColor {
    CGColor(red: r, green: g, blue: b, alpha: a)
}

// 1. Rounded-square tile, Apple icon grid: 824 px square centred, radius 185.
let tile = CGRect(x: 100, y: 100, width: 824, height: 824)
ctx.saveGState()
ctx.addPath(CGPath(roundedRect: tile, cornerWidth: 185, cornerHeight: 185, transform: nil))
ctx.clip()
let gradient = CGGradient(colorsSpace: cs,
                          colors: [rgb(1.00, 0.50, 0.16), rgb(1.00, 0.70, 0.14)] as CFArray,
                          locations: [0, 1])!
ctx.drawLinearGradient(gradient, start: CGPoint(x: 512, y: 924), end: CGPoint(x: 512, y: 100), options: [])
ctx.restoreGState()

// 2. Label, drawn in a local frame centred on the icon and rotated slightly.
ctx.saveGState()
ctx.translateBy(x: 512, y: 512)
ctx.rotate(by: -0.14)

let L: CGFloat = -250, R: CGFloat = 250, B: CGFloat = -180, T: CGFloat = 180
let r: CGFloat = 36   // corner radius
let c: CGFloat = 90   // cut-off size, top-right corner
let label = CGMutablePath()
label.move(to: CGPoint(x: L + r, y: B))
label.addLine(to: CGPoint(x: R - r, y: B))
label.addArc(tangent1End: CGPoint(x: R, y: B), tangent2End: CGPoint(x: R, y: B + r), radius: r)
label.addLine(to: CGPoint(x: R, y: T - c))
label.addLine(to: CGPoint(x: R - c, y: T))
label.addLine(to: CGPoint(x: L + r, y: T))
label.addArc(tangent1End: CGPoint(x: L, y: T), tangent2End: CGPoint(x: L, y: T - r), radius: r)
label.addLine(to: CGPoint(x: L, y: B + r))
label.addArc(tangent1End: CGPoint(x: L, y: B), tangent2End: CGPoint(x: L + r, y: B), radius: r)
label.closeSubpath()

ctx.saveGState()
ctx.setShadow(offset: CGSize(width: 0, height: -16), blur: 34, color: rgb(0.25, 0.08, 0, 0.35))
ctx.addPath(label)
ctx.setFillColor(rgb(1, 1, 1))
ctx.fillPath()
ctx.restoreGState()

// Black bars suggest printed text, left-aligned with decreasing length.
ctx.setFillColor(rgb(0.10, 0.08, 0.07))
let bars: [CGRect] = [
    CGRect(x: -190, y: 46, width: 300, height: 60),
    CGRect(x: -190, y: -24, width: 230, height: 50),
    CGRect(x: -190, y: -94, width: 150, height: 44),
]
for bar in bars {
    ctx.addPath(CGPath(roundedRect: bar, cornerWidth: bar.height / 2, cornerHeight: bar.height / 2, transform: nil))
    ctx.fillPath()
}

// Perforation line near the bottom, as on a label cut from a roll.
ctx.setStrokeColor(rgb(0.80, 0.78, 0.76))
ctx.setLineWidth(8)
ctx.setLineCap(.round)
ctx.setLineDash(phase: 0, lengths: [10, 16])
ctx.move(to: CGPoint(x: -200, y: -132))
ctx.addLine(to: CGPoint(x: 200, y: -132))
ctx.strokePath()
ctx.restoreGState()

// 3. Write PNG.
guard let image = ctx.makeImage(),
      let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: outPath) as CFURL,
                                                 UTType.png.identifier as CFString, 1, nil) else {
    fatalError("cannot create image destination")
}
CGImageDestinationAddImage(dest, image, nil)
guard CGImageDestinationFinalize(dest) else { fatalError("write failed") }
print(outPath)
