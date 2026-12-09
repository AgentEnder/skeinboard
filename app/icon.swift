// Draws the app icon: three columns of cards on a dark rounded tile.
import AppKit

let side: CGFloat = 1024
let image = NSImage(size: NSSize(width: side, height: side))
image.lockFocus()

let tile = NSBezierPath(roundedRect: NSRect(x: 64, y: 64, width: 896, height: 896), xRadius: 200, yRadius: 200)
NSGradient(starting: NSColor(red: 0.13, green: 0.17, blue: 0.31, alpha: 1), ending: NSColor(red: 0.04, green: 0.05, blue: 0.10, alpha: 1))!
    .draw(in: tile, angle: -90)

let lanes: [(NSColor, [CGFloat])] = [
    (NSColor(red: 0.32, green: 0.88, blue: 0.48, alpha: 1), [150, 110, 190]),
    (NSColor(red: 1.00, green: 0.54, blue: 0.29, alpha: 1), [200, 130]),
    (NSColor(red: 0.35, green: 0.69, blue: 1.00, alpha: 1), [120, 170, 100]),
]
for (column, (color, cards)) in lanes.enumerated() {
    let x = 190 + CGFloat(column) * 225
    var top: CGFloat = 800
    for height in cards {
        let card = NSRect(x: x, y: top - height, width: 190, height: height)
        NSColor(red: 0.10, green: 0.14, blue: 0.25, alpha: 1).setFill()
        NSBezierPath(roundedRect: card, xRadius: 26, yRadius: 26).fill()
        color.setFill()
        NSBezierPath(roundedRect: NSRect(x: x, y: top - height, width: 22, height: height), xRadius: 11, yRadius: 11).fill()
        top -= height + 26
    }
}
image.unlockFocus()

let bitmap = NSBitmapImageRep(data: image.tiffRepresentation!)!
try! bitmap.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
