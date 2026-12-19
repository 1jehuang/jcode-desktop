// A menu bar process under Jcode.app/Contents/MacOS registers as Desktop in
// LaunchServices. Enter the actual runtime via its own bundle path, including
// when a user or a previously installed daemon invokes the old CLI location.
#include <limits.h>
#include <mach-o/dyld.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

int main(int argc, char **argv) {
    (void)argc;
    char path[PATH_MAX], resolved[PATH_MAX];
    uint32_t size = sizeof(path);
    if (_NSGetExecutablePath(path, &size) != 0 || !realpath(path, resolved)) {
        fputs("jcode: cannot locate the packaged runtime\n", stderr);
        return 126;
    }
    const char suffix[] = "/MacOS/jcode";
    size_t length = strlen(resolved);
    if (length < sizeof(suffix) || strcmp(resolved + length - strlen(suffix), suffix)) {
        fputs("jcode: unexpected packaged CLI location\n", stderr);
        return 126;
    }
    // Preserve /desktop lookup next to the original CLI and explicit overrides.
    if (strlcpy(path, resolved, sizeof(path)) >= sizeof(path) ||
        strlcat(path, "-desktop", sizeof(path)) >= sizeof(path) ||
        setenv("JCODE_DESKTOP_BIN", path, 0) != 0) return 126;

    resolved[length - strlen(suffix)] = '\0';
    if (strlcat(resolved, "/Helpers/JcodeRuntime.app/Contents/MacOS/jcode",
                sizeof(resolved)) >= sizeof(resolved)) return 126;
    // No shell, extra parent process, or lost arguments, descriptors or PID.
    execv(resolved, argv);
    perror("jcode: cannot execute packaged runtime");
    return 126;
}
