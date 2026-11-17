import FileProvider
import Foundation

// Registers the spike domain, writes the outcome to /tmp/fpspike-result.txt, exits.
let domain = NSFileProviderDomain(identifier: NSFileProviderDomainIdentifier("droiddeck-spike"), displayName: "DroidDeck Spike")
let done = DispatchSemaphore(value: 0)
var result = ""
if CommandLine.arguments.contains("--remove") || FileManager.default.fileExists(atPath: NSTemporaryDirectory() + "remove") {
    NSFileProviderManager.remove(domain) { e in print(e.map { "REMOVE FAILED: \($0)" } ?? "REMOVED"); done.signal() }
    _ = done.wait(timeout: .now() + 20)
    exit(0)
}
NSFileProviderManager.add(domain) { error in
    result = error.map { "ADD FAILED: \($0)" } ?? "ADD OK"
    done.signal()
}
_ = done.wait(timeout: .now() + 20)
if result == "ADD OK", let m = NSFileProviderManager(for: domain) {
    let s2 = DispatchSemaphore(value: 0)
    m.getUserVisibleURL(for: .rootContainer) { url, err in
        result += "\nURL: \(url?.path ?? "nil") \(err.map { "\($0)" } ?? "")"
        s2.signal()
    }
    _ = s2.wait(timeout: .now() + 20)
}
try? result.write(toFile: NSTemporaryDirectory() + "fpspike-result.txt", atomically: true, encoding: .utf8)
print(result)
