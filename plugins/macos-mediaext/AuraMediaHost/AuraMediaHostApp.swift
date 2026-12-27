import SwiftUI

@main
struct AuraMediaHostApp: App {
    var body: some Scene {
        WindowGroup {
            VStack(alignment: .leading, spacing: 14) {
                Text("AURA Media Extension Host")
                    .font(.title2.bold())
                Text("This host app registers the AURA Format Reader extension for macOS 15+ QuickTime Player, Finder Quick Look, Safari, and AVFoundation apps.")
                    .font(.body)
                Text("To enable it:\n1. Open System Settings → General → Login Items & Extensions\n2. Click the info (i) button next to Media Extensions\n3. Toggle ON \"AURA Format Reader\"")
                    .font(.callout)
                    .padding()
                    .background(Color.secondary.opacity(0.12))
                    .cornerRadius(8)
                Text("Note: Apple Music (Music.app) does not load third-party MediaExtension format readers.")
                    .font(.footnote)
                    .foregroundColor(.secondary)
            }
            .padding(24)
            .frame(minWidth: 460)
        }
    }
}
