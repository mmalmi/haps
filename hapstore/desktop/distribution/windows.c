/* Hapstore's GUI-subsystem entry point. Use only Windows' system DLLs. */
#include <windows.h>

static WCHAR haps[32768], python[32768];
static STARTUPINFOW startup;
static PROCESS_INFORMATION process;

void HapstoreMain(void) {
    const DWORD capacity = sizeof(haps) / sizeof(*haps);
    DWORD length = GetModuleFileNameW(NULL, haps, capacity);
    if (!length || length >= capacity) goto error;
    while (length && haps[length - 1] != L'\\') --length;
    if (!length || length + sizeof(L"runtime\\pythonw.exe") / sizeof(WCHAR) > capacity) goto error;
    haps[length] = 0;
    lstrcpyW(python, haps);
    lstrcatW(python, L"runtime\\pythonw.exe");
    lstrcatW(haps, L"haps.exe");
    if (GetFileAttributesW(python) == INVALID_FILE_ATTRIBUTES ||
        !SetEnvironmentVariableW(L"HAPS_PYTHON", python)) goto error;

    /* lpApplicationName selects the exact executable, even in a moved folder. */
    WCHAR arguments[] = L"haps.exe gui";
    startup.cb = sizeof(startup);
    if (!CreateProcessW(haps, arguments, NULL, NULL, FALSE, CREATE_NO_WINDOW,
                        NULL, NULL, &startup, &process)) goto error;
    CloseHandle(process.hThread);
    WaitForSingleObject(process.hProcess, INFINITE);
    DWORD status = 1;
    GetExitCodeProcess(process.hProcess, &status);
    CloseHandle(process.hProcess);
    if (status == 0) ExitProcess(0);
error:
    MessageBoxW(NULL, L"Extract the complete download into a folder, then open Hapstore again.",
                L"Hapstore could not open", MB_OK | MB_ICONERROR);
    ExitProcess(1);
}
