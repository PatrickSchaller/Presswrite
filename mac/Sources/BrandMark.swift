import CoreGraphics

enum BrandMark {
    /// Five evenly spaced bars share a vertical midpoint.
    static func path(in rect: CGRect) -> CGPath {
        let path = CGMutablePath()
        let heights: [CGFloat] = [0.26, 0.56, 1, 0.66, 0.34]
        let width = rect.width * 0.126
        let spacing = (rect.width - width) / CGFloat(heights.count - 1)
        for (index, fraction) in heights.enumerated() {
            let height = rect.height * fraction
            let bar = CGRect(x: rect.minX + CGFloat(index) * spacing, y: rect.midY - height / 2,
                             width: width, height: height)
            path.addRoundedRect(in: bar, cornerWidth: width / 2, cornerHeight: width / 2)
        }
        return path
    }
}
