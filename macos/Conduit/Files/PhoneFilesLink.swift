import ConduitHelpers
import Foundation

extension FileItem: PhoneFile {}

/// One phone's files for a batch. It keeps the client it began with: after a switch to another
/// phone, what is still running fails instead of touching that phone's files.
struct PhoneFilesLink: PhoneFileStore {
    let client: ConduitClient

    func list(_ dir: String, offset: UInt32, limit: UInt32) async throws -> (entries: [FileItem], hasMore: Bool) {
        let page = try await client.vfsList(path: dir, offset: offset, limit: limit)
        return (page.entries, page.hasMore)
    }

    func makeFolder(_ path: String) async throws { try await client.vfsMkdir(path: path) }

    func upload(_ local: URL, to remote: String, overwrite: Bool) async throws {
        try await client.uploadFile(local.path, to: remote, overwrite: overwrite)
    }

    func download(_ remote: String, to local: URL) async throws {
        try await client.downloadFile(remote, to: local.path)
    }

    func rename(_ from: String, to: String) async throws { try await client.vfsRename(from: from, to: to, overwrite: false) }

    func delete(_ path: String, recursive: Bool) async throws { try await client.vfsDelete(path: path, recursive: recursive) }

    func isConflict(_ error: Error) -> Bool {
        if case ConduitError.Conflict = error { return true }
        return false
    }

    func explain(_ error: Error) -> String { FileBrowserStore.message(for: error) }
}
