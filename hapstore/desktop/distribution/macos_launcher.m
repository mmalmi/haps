#import <AppKit/AppKit.h>
#include <unistd.h>

int main(void) {
    @autoreleasepool {
        NSURL *contents = [NSBundle.mainBundle.bundleURL URLByAppendingPathComponent:@"Contents"];
        NSURL *helpers = [contents URLByAppendingPathComponent:@"Helpers"];
        NSURL *cli = [helpers URLByAppendingPathComponent:@"haps"];
        NSURL *python = [contents URLByAppendingPathComponent:@"Resources/hapstore-python"];
        NSURL *ui = [contents URLByAppendingPathComponent:@"Resources/hapstore.py"];
        const char *path = getenv("PATH");
        NSString *search = [NSString stringWithFormat:@"%@:%s", helpers.path, path ? path : "/usr/bin:/bin"];
        setenv("PATH", search.fileSystemRepresentation, 1);
        setenv("HAPS_PYTHON", python.fileSystemRepresentation, 1);
        unsetenv("TCL_LIBRARY");
        unsetenv("TK_LIBRARY");
        const char *home = getenv("HAPS_HOME");
        execl(python.fileSystemRepresentation, "python", "-I", ui.fileSystemRepresentation,
              "--haps", cli.fileSystemRepresentation, home ? "--home" : NULL, home, NULL);

        [NSApplication sharedApplication];
        NSAlert *alert = [[NSAlert alloc] init];
        alert.messageText = @"Iris App Store could not open";
        alert.informativeText = @"Install a fresh copy from appstore.iris.to.";
        [alert runModal];
        return 1;
    }
}
