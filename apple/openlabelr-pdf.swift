// Renders every page of a PDF to PNG on a white background, 300 dpi.
// Usage: openlabelr-pdf <input.pdf> <outdir>  -> outdir/page-0001.png, page-0002.png, …
// Built without -parse-as-library: this file has top-level code.

import CoreGraphics
import Foundation
import ImageIO

let maxPages = 200
let scale = 300.0 / 72.0
/// Most pixels per page (an A4 page at 300 dpi has about 8.7 million).
let maxPixels = 40_000_000.0

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(1)
}

let args = CommandLine.arguments
guard args.count == 3 else { fail("Aufruf: openlabelr-pdf <datei.pdf> <ausgabeordner>") }

guard let document = CGPDFDocument(URL(fileURLWithPath: args[1]) as CFURL), document.numberOfPages > 0 else {
    fail("PDF nicht lesbar: \(args[1])")
}
let pageCount = document.numberOfPages
guard pageCount <= maxPages else { fail("PDF hat \(pageCount) Seiten, erlaubt sind höchstens \(maxPages)") }

let outDir = URL(fileURLWithPath: args[2], isDirectory: true)
do {
    try FileManager.default.createDirectory(at: outDir, withIntermediateDirectories: true)
} catch {
    fail("Ordner nicht anlegbar: \(error.localizedDescription)")
}

for number in 1...pageCount {
    guard let page = document.page(at: number) else { fail("Seite \(number) nicht lesbar") }
    let box = page.getBoxRect(.mediaBox)
    guard box.width >= 1, box.height >= 1, box.width.isFinite, box.height.isFinite else { fail("Seite \(number) hat kein gültiges Format") }
    // A huge page is rendered coarser instead of taking gigabytes; a label needs far less.
    let pageScale = min(scale, (maxPixels / (box.width * box.height)).squareRoot())
    let width = max(1, Int((box.width * pageScale).rounded()))
    let height = max(1, Int((box.height * pageScale).rounded()))
    guard let context = CGContext(
        data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
        space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
    ) else { fail("Seite \(number): Bitmap nicht anlegbar") }

    context.setFillColor(CGColor(red: 1, green: 1, blue: 1, alpha: 1))
    context.fill(CGRect(x: 0, y: 0, width: width, height: height))
    // Maps the page box onto the bitmap, so page origin and rotation are handled too.
    context.concatenate(page.getDrawingTransform(.mediaBox, rect: CGRect(x: 0, y: 0, width: width, height: height), rotate: 0, preserveAspectRatio: true))
    context.drawPDFPage(page)

    guard let image = context.makeImage() else { fail("Seite \(number): Bild nicht erzeugbar") }
    let target = outDir.appendingPathComponent(String(format: "page-%04d.png", number))
    guard let destination = CGImageDestinationCreateWithURL(target as CFURL, "public.png" as CFString, 1, nil) else {
        fail("\(target.lastPathComponent) nicht anlegbar")
    }
    CGImageDestinationAddImage(destination, image, nil)
    guard CGImageDestinationFinalize(destination) else { fail("\(target.lastPathComponent) nicht schreibbar") }
}
