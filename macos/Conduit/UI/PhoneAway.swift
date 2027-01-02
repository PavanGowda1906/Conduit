import ConduitHelpers
import SwiftUI

/// A page that has nothing to show without the phone.
struct PhoneAwayPage: View {
    @EnvironmentObject private var env: AppEnvironment
    let icon: String
    /// "Its files"
    let what: String

    var body: some View {
        let step = HomeStep(env)
        PixelEmptyState(icon: icon, title: step.awayTitle, message: env.tunnel.lastError ?? step.awayText(what), button: step.leadsOn) {
            step.leadOn(env)
        }
    }
}

extension HomeStep {
    @MainActor
    func leadOn(_ env: AppEnvironment) {
        switch self {
        case .pair: env.commands.show(.home)
        case .pairAgain: if let phone = env.pairing.pairedPeerId { env.phones.pairAgain(phone) }
        case .connect: env.tunnel.connect()
        case .tryNow: env.tunnel.probeNow()
        case .wait: break
        }
    }
}
