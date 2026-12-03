/* Hapstore's GUI-subsystem entry point. Use only Windows' system DLLs. */
#include <windows.h>

static WCHAR root[32768], python[32768], arguments[32768];
static STARTUPINFOW startup;
static PROCESS_INFORMATION process;

void HapstoreMain(void) {
    const DWORD capacity = sizeof(root) / sizeof(*root);
    DWORD length = GetModuleFileNameW(NULL, root, capacity);
    if (!length || length >= capacity) goto error;
    while (length && root[length - 1] != L'\\') --length;
    if (!length || length + sizeof(L"runtime\\pythonw.exe") / sizeof(WCHAR) > capacity) goto error;
    root[length] = 0;
    lstrcpyW(python, root);
    lstrcatW(python, L"runtime\\pythonw.exe");
    if (GetFileAttributesW(python) == INVALID_FILE_ATTRIBUTES) goto error;

    /* lpApplicationName selects the exact executable, even in a moved folder. */
    if (2 * length + sizeof(L"pythonw.exe -B -I \"hapstore.py\" --haps \"haps.exe\"") / sizeof(WCHAR) > capacity) goto error;
    lstrcpyW(arguments, L"pythonw.exe -B -I \"");
    lstrcatW(arguments, root);
    lstrcatW(arguments, L"hapstore.py\" --haps \"");
    lstrcatW(arguments, root);
    lstrcatW(arguments, L"haps.exe\"");
    startup.cb = sizeof(startup);
    if (!CreateProcessW(python, arguments, NULL, NULL, FALSE, CREATE_NO_WINDOW,
                        NULL, root, &startup, &process)) goto error;
    CloseHandle(process.hThread);
    WaitForSingleObject(process.hProcess, INFINITE);
    DWORD status = 1;
    GetExitCodeProcess(process.hProcess, &status);
    CloseHandle(process.hProcess);
    if (status == 0) ExitProcess(0);
error:
    MessageBoxW(NULL, L"Extract the complete download into a folder, then open Iris App Store again.",
                L"Iris App Store could not open", MB_OK | MB_ICONERROR);
    ExitProcess(1);
}
