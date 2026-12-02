#import <AppKit/AppKit.h>
#include <unistd.h>

int main(void) {
    @autoreleasepool {
        NSURL *contents = [NSBundle.mainBundle.bundleURL URLByAppendingPathComponent:@"Contents"];
        NSURL *helpers = [contents URLByAppendingPathComponent:@"Helpers"];
        NSURL *cli = [helpers URLByAppendingPathComponent:@"haps"];
        NSURL *python = [contents URLByAppendingPathComponent:@"Resources/hapstore-python"];
        const char *path = getenv("PATH");
        NSString *search = [NSString stringWithFormat:@"%@:%s", helpers.path, path ? path : "/usr/bin:/bin"];
        setenv("PATH", search.fileSystemRepresentation, 1);
        setenv("HAPS_PYTHON", python.fileSystemRepresentation, 1);
        unsetenv("TCL_LIBRARY");
        unsetenv("TK_LIBRARY");
        execl(cli.fileSystemRepresentation, "haps", "gui", NULL);

        [NSApplication sharedApplication];
        NSAlert *alert = [[NSAlert alloc] init];
        alert.messageText = @"Hapstore could not open";
        alert.informativeText = @"Install a fresh copy from the Hapstore download.";
        [alert runModal];
        return 1;
    }
}
