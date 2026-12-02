import Foundation

/// Failures while finding or installing an update, with text shown in Settings.
enum UpdateError: LocalizedError, Equatable {
    case badResponse(Int)
    case missingAsset(String)
    case checksumMismatch
    case checksumMissing(String)
    case badBundle(String)
    case badSignature(String)
    case notReplaceable(String)
    case extractFailed

    var errorDescription: String? {
        switch self {
        case .badResponse(let code): return "GitHub returned HTTP \(code)."
        case .missingAsset(let name): return "The latest release has no \(name)."
        case .checksumMismatch: return "The download doesn't match its published checksum."
        case .checksumMissing(let name): return "checksums-sha256.txt has no entry for \(name)."
        case .badBundle(let why): return "The downloaded app looks wrong: \(why)"
        case .badSignature(let why): return "The downloaded app's signature failed: \(why)"
        case .notReplaceable(let why): return why
        case .extractFailed: return "Couldn't unzip the downloaded app."
        }
    }
}

/// Reads the newest release of faulker/dotsync from the GitHub REST API.
struct GitHubReleaseSource: ReleaseSource {
    static let latestURL = URL(string: "https://api.github.com/repos/faulker/dotsync/releases/latest")!

    var session: URLSession = .shared

    /// Fetches and parses `releases/latest`. GitHub never returns drafts or prereleases there.
    func latest() async throws -> Release {
        var request = URLRequest(url: Self.latestURL)
        request.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
        request.setValue("Dotsync-Updater", forHTTPHeaderField: "User-Agent")
        request.timeoutInterval = 30
        let (data, response) = try await session.data(for: request)
        let code = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard code == 200 else { throw UpdateError.badResponse(code) }
        return try Self.parse(data)
    }

    /// Decodes a release JSON body and picks out the app zip and checksums assets.
    static func parse(_ data: Data) throws -> Release {
        struct Asset: Decodable {
            let name: String
            let browser_download_url: URL
        }
        struct Body: Decodable {
            let tag_name: String
            let html_url: URL?
            let assets: [Asset]
        }
        let body = try JSONDecoder().decode(Body.self, from: data)
        guard let app = body.assets.first(where: { $0.name.hasPrefix("Dotsync-") && $0.name.hasSuffix("-macos.zip") }) else {
            throw UpdateError.missingAsset("macOS app zip")
        }
        guard let sums = body.assets.first(where: { $0.name == "checksums-sha256.txt" }) else {
            throw UpdateError.missingAsset("checksums-sha256.txt")
        }
        var version = body.tag_name
        if version.hasPrefix("v") { version.removeFirst() }
        return Release(
            tag: body.tag_name,
            version: version,
            appAssetName: app.name,
            appAssetURL: app.browser_download_url,
            checksumsURL: sums.browser_download_url,
            pageURL: body.html_url
        )
    }
}
