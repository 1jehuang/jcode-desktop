// Use the installed GUI's PID, not a bundle-wide Apple Event. The CLI in the
// same app bundle can also register an AppKit process for the menu bar.
import AppKit
import Darwin

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data("::error::\(message)\n".utf8))
    exit(1)
}

let args = CommandLine.arguments
guard (3...4).contains(args.count), let pid = pid_t(args[1]), pid > 1 else {
    fail("Usage: quit-macos-desktop PID /path/to/Jcode.app [menu-pid]")
}
let bundleID = "dev.solosystems.jcode.desktop"
let executable = URL(fileURLWithPath: args[2])
    .appendingPathComponent("Contents/MacOS/jcode-desktop").resolvingSymlinksInPath()
let desktops = NSRunningApplication.runningApplications(withBundleIdentifier: bundleID)
for app in desktops {
    print("Registered \(bundleID) pid=\(app.processIdentifier) policy=\(app.activationPolicy.rawValue) executable=\(app.executableURL?.path ?? "unknown")")
}
if args.count == 4 {
    let runtimeID = "dev.solosystems.jcode.runtime"
    let helpers = NSRunningApplication.runningApplications(withBundleIdentifier: runtimeID)
    guard desktops.count == 1, helpers.count == 1, let helper = helpers.first,
          helper.processIdentifier == pid_t(args[3]), helper.activationPolicy == .accessory else {
        fail("Expected one GUI and one separately registered menu bar process, pid=\(args[3])")
    }
    print("Registered \(runtimeID) pid=\(helper.processIdentifier) as the sole accessory")
}
guard let gui = NSRunningApplication(processIdentifier: pid),
      gui.bundleIdentifier == bundleID, gui.activationPolicy == .regular,
      gui.executableURL?.resolvingSymlinksInPath().path == executable.path else {
    fail("PID \(pid) is not the installed GUI at \(executable.path)")
}

let start = ProcessInfo.processInfo.systemUptime
print("Requesting AppKit quit for jcode-desktop pid=\(pid)")
guard gui.terminate() else { fail("AppKit rejected quit for pid=\(pid)") }
// terminate() only requests exit. Never count a fallback signal as success.
while kill(pid, 0) == 0 {
    if ProcessInfo.processInfo.systemUptime - start >= 30 {
        fail("GUI pid=\(pid) still running 30s after AppKit quit")
    }
    Thread.sleep(forTimeInterval: 0.1)
}
guard errno == ESRCH else { fail("Cannot verify exit for pid=\(pid)") }
let elapsed = Int((ProcessInfo.processInfo.systemUptime - start) * 1000)
print("AppKit quit completed for jcode-desktop pid=\(pid) in \(elapsed)ms")
