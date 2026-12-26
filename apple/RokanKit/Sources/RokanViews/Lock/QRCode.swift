// Recovery phrase QR code. Use nearest-neighbor sampling and whole points per module so integral display
// scales give every module the same pixel width. Keep the caller's white margin and disable interpolation.
import CoreImage
import CoreImage.CIFilterBuiltins

enum QRCode {
    static let scale: CGFloat = 8

    static func side(_ image: CGImage, fitting target: CGFloat) -> CGFloat {
        let modules = CGFloat(image.width) / scale
        return modules * max((target / modules).rounded(.down), 1)
    }

    static func image(for text: String) -> CGImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(text.utf8)
        filter.correctionLevel = "M"
        guard let output = filter.outputImage?.samplingNearest().transformed(by: CGAffineTransform(scaleX: scale, y: scale))
        else { return nil }
        return CIContext().createCGImage(output, from: output.extent)
    }
}
