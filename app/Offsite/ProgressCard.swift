import OffsiteKit
import SwiftUI

/// The running sync, at the top of the panel: a thin bar and a few calm lines.
/// Every number comes from the engine's report; nothing is worked out here.
struct ProgressCard: View {
    let progress: LiveProgress

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if let place = progress.place {
                Text(place)
                    .font(.system(size: 11))
                    .foregroundStyle(.secondary)
            }
            Group {
                if let fraction = progress.fraction {
                    ProgressView(value: fraction)
                } else {
                    ProgressView() // indeterminate while looking for changes
                }
            }
            .progressViewStyle(.linear)
            .controlSize(.small)
            if let counts = progress.counts {
                Text(counts)
                    .font(.system(size: 11))
                    .monospacedDigit()
            }
            if let pace = progress.pace {
                Text(pace)
                    .font(.system(size: 11))
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
            }
            if let file = progress.currentFile {
                Text(file)
                    .font(.system(size: 10))
                    .foregroundStyle(.tertiary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .help(file)
            }
            if progress.lastErrorCount > 0 {
                Label(progress.lastErrorCount == 1 ? String(localized: "1 file had a problem and is tried again") : String(localized: "\(Format.number(progress.lastErrorCount)) files had problems and are tried again"),
                      systemImage: "exclamationmark.triangle.fill")
                    .font(.system(size: 11))
                    .foregroundStyle(.orange)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 14)
        .padding(.bottom, 8)
        .accessibilityElement(children: .combine)
    }
}

/// The menu bar symbol: what state things are in, moving gently while a sync runs.
struct MenuBarLabel: View {
    @ObservedObject var model: AppModel
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let live = model.progress != nil
        Image(systemName: live ? "arrow.triangle.2.circlepath.icloud" : MenuBarIcon.symbol(for: model.summary.kind))
            .symbolEffect(.pulse, options: .repeating, isActive: live && !reduceMotion)
            .help(model.progress?.short ?? model.summary.text)
            .accessibilityLabel("Offsite: \(model.progress?.short ?? model.summary.text)")
    }
}
