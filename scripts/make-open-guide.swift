// Draws the page that shows how to open Conduit although macOS blocks it: a PDF for the disk image and a PNG for
// the README. Run on a Mac:  swift scripts/make-open-guide.swift
import AppKit
import SwiftUI

let ink = Color(red: 0.11, green: 0.12, blue: 0.15), soft = Color(red: 0.38, green: 0.40, blue: 0.45)
let blue = Color(red: 0.16, green: 0.42, blue: 0.93), paper = Color(red: 0.955, green: 0.96, blue: 0.975)

struct Key: View {
    let text: String
    var main = false
    var body: some View {
        Text(text).font(.system(size: 13, weight: .medium)).foregroundStyle(main ? .white : ink)
            .padding(.horizontal, 14).padding(.vertical, 6)
            .background(main ? blue : Color(white: 0.88), in: RoundedRectangle(cornerRadius: 7))
    }
}

struct Pointer: View {
    var body: some View {
        Image(systemName: "cursorarrow").font(.system(size: 22, weight: .bold)).foregroundStyle(.black)
            .shadow(color: .white, radius: 1)
    }
}

struct Panel<Picture: View>: View {
    let number: Int, title: String, words: String
    @ViewBuilder let picture: Picture
    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            picture.frame(width: 268, height: 206).background(paper, in: RoundedRectangle(cornerRadius: 16))
            HStack(alignment: .top, spacing: 10) {
                Text("\(number)").font(.system(size: 15, weight: .bold)).foregroundStyle(.white)
                    .frame(width: 28, height: 28).background(blue, in: Circle())
                VStack(alignment: .leading, spacing: 5) {
                    Text(title).font(.system(size: 17, weight: .semibold)).foregroundStyle(ink)
                    Text(words).font(.system(size: 13)).foregroundStyle(soft).fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .frame(width: 268, alignment: .topLeading)
    }
}

struct Card<Content: View>: View {
    @ViewBuilder let content: Content
    var body: some View {
        content.padding(16).frame(width: 226)
            .background(.white, in: RoundedRectangle(cornerRadius: 13)).shadow(color: .black.opacity(0.14), radius: 9, y: 3)
    }
}

struct Page: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 26) {
            VStack(alignment: .leading, spacing: 6) {
                Text("Opening Conduit the first time").font(.system(size: 30, weight: .bold)).foregroundStyle(ink)
                Text("macOS blocks apps that Apple has not checked. Conduit is one of them, so it needs your OK once.")
                    .font(.system(size: 15)).foregroundStyle(soft)
            }
            HStack(alignment: .top, spacing: 28) {
                Panel(number: 1, title: "Drag, then open", words: "Drag Conduit onto Applications. Open it there. macOS says it was not opened: click Done, not Move to Trash.") {
                    Card {
                        VStack(spacing: 11) {
                            Image(systemName: "exclamationmark.triangle.fill").font(.system(size: 28)).foregroundStyle(.yellow)
                            Text("“Conduit” Not Opened").font(.system(size: 13, weight: .bold)).foregroundStyle(ink)
                            HStack(spacing: 8) { Key(text: "Move to Trash"); Key(text: "Done", main: true).overlay(alignment: .bottomTrailing) { Pointer().offset(x: 10, y: 14) } }
                                .fixedSize()
                        }
                    }
                }
                Panel(number: 2, title: "Click Open Anyway", words: "Open System Settings › Privacy & Security and scroll down to Security. The button is there for about an hour.") {
                    Card {
                        VStack(alignment: .leading, spacing: 11) {
                            Label("Privacy & Security", systemImage: "hand.raised.fill").font(.system(size: 13, weight: .bold)).foregroundStyle(ink)
                            Divider()
                            Text("“Conduit” was blocked to protect your Mac.").font(.system(size: 12)).foregroundStyle(soft)
                                .fixedSize(horizontal: false, vertical: true)
                            Key(text: "Open Anyway").frame(maxWidth: .infinity, alignment: .trailing)
                                .overlay(alignment: .bottomTrailing) { Pointer().offset(x: -14, y: 14) }
                        }
                    }
                }
                Panel(number: 3, title: "Confirm", words: "Click Open Anyway once more and use your password or Touch ID. From then on Conduit opens like any other app.") {
                    Card {
                        VStack(spacing: 11) {
                            Image(systemName: "touchid").font(.system(size: 32)).foregroundStyle(.pink)
                            Text("Open “Conduit”?").font(.system(size: 13, weight: .bold)).foregroundStyle(ink)
                            Key(text: "Open Anyway").overlay(alignment: .bottomTrailing) { Pointer().offset(x: 10, y: 14) }
                        }
                    }
                }
            }
            Text("On macOS 13 and 14: hold Control, click Conduit in Applications, choose Open, then Open again.")
                .font(.system(size: 13)).foregroundStyle(soft)
        }
        .padding(40)
        .background(.white)
        .environment(\.colorScheme, .light)
    }
}

@MainActor func draw() throws {
    let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
    let renderer = ImageRenderer(content: Page())
    renderer.scale = 2
    guard let image = renderer.cgImage, let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])
    else { fatalError("nothing drawn") }
    try png.write(to: root.appendingPathComponent("docs/images/open-conduit.png"))
    let pdf = root.appendingPathComponent("macos/dmg/How to open Conduit.pdf")
    renderer.render { size, paint in
        var box = CGRect(origin: .zero, size: size)
        guard let context = CGContext(pdf as CFURL, mediaBox: &box, nil) else { fatalError("no PDF") }
        context.beginPDFPage(nil)
        paint(context)
        context.endPDFPage()
        context.closePDF()
    }
}

try MainActor.assumeIsolated { try draw() }
