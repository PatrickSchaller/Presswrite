import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

@main
struct RenderIcon {
    private static let colorSpace = CGColorSpace(name: CGColorSpace.sRGB)!

    static func main() throws {
        let folder = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
        let iconset = folder.appendingPathComponent("Presswrite.iconset", isDirectory: true)
        try FileManager.default.createDirectory(at: iconset, withIntermediateDirectories: true)
        for size in [16, 32, 128, 256, 512] {
            for scale in [1, 2] {
                let suffix = scale == 2 ? "@2x" : ""
                let url = iconset.appendingPathComponent("icon_\(size)x\(size)\(suffix).png")
                try render(size: size * scale, to: url)
            }
        }
        try render(size: 256, to: folder.appendingPathComponent("Presswrite.png"))
    }

    private static func render(size: Int, to url: URL) throws {
        guard let context = CGContext(data: nil, width: size, height: size, bitsPerComponent: 8,
                                      bytesPerRow: 0, space: colorSpace,
                                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else {
            throw CocoaError(.fileWriteUnknown)
        }
        context.scaleBy(x: CGFloat(size) / 1024, y: CGFloat(size) / 1024)
        let tile = CGRect(x: 120, y: 130, width: 784, height: 784)
        let edge = CGPath(roundedRect: tile, cornerWidth: 184, cornerHeight: 184, transform: nil)
        let center = CGPoint(x: 480, y: 570)

        context.saveGState()
        context.setShadow(offset: CGSize(width: 0, height: -22), blur: 38,
                          color: color(0.04, 0.08, 0.21, 0.36))
        context.setFillColor(color(0.05, 0.10, 0.27))
        context.addPath(edge)
        context.fillPath()
        context.restoreGState()

        context.saveGState()
        context.addPath(edge)
        context.clip()
        let surface = gradient([color(0.035, 0.09, 0.26), color(0.09, 0.22, 0.51), color(0.23, 0.42, 0.78)])
        context.drawLinearGradient(surface, start: CGPoint(x: 740, y: 110), end: CGPoint(x: 240, y: 950),
                                   options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
        let glow = gradient([color(0.32, 0.67, 1, 0.40), color(0.32, 0.67, 1, 0)])
        context.drawRadialGradient(glow, startCenter: center, startRadius: 0, endCenter: center, endRadius: 470,
                                   options: [.drawsAfterEndLocation])
        context.restoreGState()

        let rim = tile.insetBy(dx: 4, dy: 4)
        context.addPath(CGPath(roundedRect: rim, cornerWidth: 180, cornerHeight: 180, transform: nil))
        context.setStrokeColor(color(0.65, 0.82, 1, 0.30))
        context.setLineWidth(6)
        context.strokePath()

        let mark = BrandMark.path(in: CGRect(x: 273, y: 336, width: 478, height: 372))
        context.saveGState()
        context.setShadow(offset: CGSize(width: 0, height: -9), blur: 20, color: color(0.02, 0.09, 0.22, 0.34))
        context.addPath(mark)
        context.setFillColor(color(0.70, 0.88, 1))
        context.fillPath()
        context.restoreGState()
        context.addPath(mark)
        context.clip()
        let ink = gradient([color(0.47, 0.80, 1), color(0.89, 0.98, 1)])
        context.drawLinearGradient(ink, start: CGPoint(x: 512, y: 330), end: CGPoint(x: 512, y: 710),
                                   options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])

        guard let image = context.makeImage(),
              let destination = CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil) else {
            throw CocoaError(.fileWriteUnknown)
        }
        CGImageDestinationAddImage(destination, image, nil)
        guard CGImageDestinationFinalize(destination) else { throw CocoaError(.fileWriteUnknown) }
    }

    private static func color(_ r: CGFloat, _ g: CGFloat, _ b: CGFloat, _ a: CGFloat = 1) -> CGColor {
        CGColor(srgbRed: r, green: g, blue: b, alpha: a)
    }

    private static func gradient(_ colors: [CGColor]) -> CGGradient {
        CGGradient(colorsSpace: colorSpace, colors: colors as CFArray, locations: nil)!
    }
}
