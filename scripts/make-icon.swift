// Draws the dotsync mark (a dot circled by two sync arrows) with CoreGraphics
// and writes the app icon set, the popover logo, and the menu bar template
// image into an asset catalog.
//
// Usage: swift scripts/make-icon.swift macos/Dotsync/Assets.xcassets

import AppKit
import CoreGraphics
import Foundation

/// Geometry in a 1024-unit square; everything scales from here.
enum Mark {
    static let center = CGPoint(x: 512, y: 512)
    static let arcRadius: CGFloat = 250
    static let dotRadius: CGFloat = 78
    /// Each arrow sweeps this arc (degrees); the two start 180 degrees apart.
    static let arcs: [(start: CGFloat, end: CGFloat)] = [(35, 145), (215, 325)]
}

/// Draws the two arrows and the center dot in `color`, scaled from 1024 units.
/// `weight` scales the stroke, so the tiny menu bar version can be bolder.
func drawMark(_ ctx: CGContext, scale: CGFloat, color: CGColor, weight: CGFloat) {
    ctx.saveGState()
    ctx.scaleBy(x: scale, y: scale)
    ctx.setStrokeColor(color)
    ctx.setFillColor(color)
    ctx.setLineWidth(64 * weight)
    ctx.setLineCap(.round)
    let c = Mark.center
    for arc in Mark.arcs {
        let start = arc.start * .pi / 180
        let end = arc.end * .pi / 180
        ctx.addArc(center: c, radius: Mark.arcRadius, startAngle: start, endAngle: end, clockwise: false)
        ctx.strokePath()
        // Arrowhead at the end, pointing along the counterclockwise tangent.
        let tip = CGPoint(x: c.x + Mark.arcRadius * cos(end), y: c.y + Mark.arcRadius * sin(end))
        let tangent = CGPoint(x: -sin(end), y: cos(end))
        let radial = CGPoint(x: cos(end), y: sin(end))
        let head: CGFloat = 78 * weight
        ctx.move(to: CGPoint(x: tip.x + tangent.x * head * 1.05, y: tip.y + tangent.y * head * 1.05))
        ctx.addLine(to: CGPoint(x: tip.x + radial.x * head - tangent.x * 18, y: tip.y + radial.y * head - tangent.y * 18))
        ctx.addLine(to: CGPoint(x: tip.x - radial.x * head - tangent.x * 18, y: tip.y - radial.y * head - tangent.y * 18))
        ctx.closePath()
        ctx.fillPath()
    }
    ctx.addEllipse(in: CGRect(x: c.x - Mark.dotRadius * weight, y: c.y - Mark.dotRadius * weight,
                              width: Mark.dotRadius * 2 * weight, height: Mark.dotRadius * 2 * weight))
    ctx.fillPath()
    ctx.restoreGState()
}

/// The full-color icon: gradient squircle with a white mark.
func drawIcon(_ ctx: CGContext, size: CGFloat) {
    let s = size / 1024
    // macOS icon grid: 824-unit tile centered in 1024, corner radius about 185.
    let tile = CGRect(x: 100 * s, y: 100 * s, width: 824 * s, height: 824 * s)
    let path = CGPath(roundedRect: tile, cornerWidth: 185 * s, cornerHeight: 185 * s, transform: nil)
    ctx.saveGState()
    ctx.addPath(path)
    ctx.clip()
    let colors = [CGColor(red: 0.31, green: 0.27, blue: 0.90, alpha: 1),   // #4F46E5
                  CGColor(red: 0.05, green: 0.65, blue: 0.91, alpha: 1)]   // #0EA5E9
    let gradient = CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: colors as CFArray, locations: [0, 1])!
    ctx.drawLinearGradient(gradient, start: CGPoint(x: 0, y: 924 * s), end: CGPoint(x: 0, y: 100 * s), options: [])
    ctx.restoreGState()
    // Keep the mark inside the tile.
    ctx.saveGState()
    ctx.translateBy(x: 512 * s, y: 512 * s)
    ctx.scaleBy(x: 0.78, y: 0.78)
    ctx.translateBy(x: -512 * s, y: -512 * s)
    drawMark(ctx, scale: s, color: CGColor(gray: 1, alpha: 1), weight: 1)
    ctx.restoreGState()
}

/// Renders `pixels` square with `draw` and writes a PNG.
func render(_ pixels: Int, to url: URL, draw: (CGContext, CGFloat) -> Void) throws {
    let ctx = CGContext(data: nil, width: pixels, height: pixels, bitsPerComponent: 8, bytesPerRow: 0,
                        space: CGColorSpaceCreateDeviceRGB(),
                        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    draw(ctx, CGFloat(pixels))
    let rep = NSBitmapImageRep(cgImage: ctx.makeImage()!)
    guard let data = rep.representation(using: .png, properties: [:]) else {
        throw NSError(domain: "make-icon", code: 1, userInfo: [NSLocalizedDescriptionKey: "PNG encode failed"])
    }
    try data.write(to: url)
}

/// Writes a Contents.json.
func writeJSON(_ object: Any, to url: URL) throws {
    let data = try JSONSerialization.data(withJSONObject: object, options: [.prettyPrinted, .sortedKeys])
    try data.write(to: url)
}

let args = CommandLine.arguments
guard args.count == 2 else {
    FileHandle.standardError.write("usage: swift make-icon.swift <Assets.xcassets>\n".data(using: .utf8)!)
    exit(2)
}
let catalog = URL(fileURLWithPath: args[1])
let fm = FileManager.default
let info = ["author": "xcode", "version": 1] as [String: Any]

do {
    try fm.createDirectory(at: catalog, withIntermediateDirectories: true)
    try writeJSON(["info": info], to: catalog.appendingPathComponent("Contents.json"))

    // App icon: every macOS slot.
    let appIcon = catalog.appendingPathComponent("AppIcon.appiconset")
    try fm.createDirectory(at: appIcon, withIntermediateDirectories: true)
    var images: [[String: String]] = []
    for points in [16, 32, 128, 256, 512] {
        for scale in [1, 2] {
            let name = "icon_\(points)x\(points)\(scale == 2 ? "@2x" : "").png"
            try render(points * scale, to: appIcon.appendingPathComponent(name)) { ctx, size in drawIcon(ctx, size: size) }
            images.append(["filename": name, "idiom": "mac", "scale": "\(scale)x", "size": "\(points)x\(points)"])
        }
    }
    try writeJSON(["images": images, "info": info], to: appIcon.appendingPathComponent("Contents.json"))

    // Popover logo: the full-color icon at 28pt.
    let logo = catalog.appendingPathComponent("Logo.imageset")
    try fm.createDirectory(at: logo, withIntermediateDirectories: true)
    var logoImages: [[String: String]] = []
    for scale in [1, 2, 3] {
        let name = "logo@\(scale)x.png"
        try render(28 * scale * 2, to: logo.appendingPathComponent(name)) { ctx, size in drawIcon(ctx, size: size) }
        logoImages.append(["filename": name, "idiom": "universal", "scale": "\(scale)x"])
    }
    try writeJSON(["images": logoImages, "info": info], to: logo.appendingPathComponent("Contents.json"))

    // Menu bar: black mark on clear, marked as a template so macOS tints it.
    let menu = catalog.appendingPathComponent("MenuBarIcon.imageset")
    try fm.createDirectory(at: menu, withIntermediateDirectories: true)
    var menuImages: [[String: String]] = []
    for scale in [1, 2, 3] {
        let name = "menubar@\(scale)x.png"
        try render(18 * scale, to: menu.appendingPathComponent(name)) { ctx, size in
            // Trim the empty margin so the mark fills the 18pt slot.
            let s = size / 1024
            ctx.translateBy(x: 512 * s, y: 512 * s)
            ctx.scaleBy(x: 1.45, y: 1.45)
            ctx.translateBy(x: -512 * s, y: -512 * s)
            drawMark(ctx, scale: s, color: CGColor(gray: 0, alpha: 1), weight: 1.25)
        }
        menuImages.append(["filename": name, "idiom": "universal", "scale": "\(scale)x"])
    }
    try writeJSON(["images": menuImages, "info": info,
                   "properties": ["template-rendering-intent": "template"]],
                  to: menu.appendingPathComponent("Contents.json"))
    print("wrote \(catalog.path)")
} catch {
    FileHandle.standardError.write("make-icon failed: \(error)\n".data(using: .utf8)!)
    exit(1)
}
