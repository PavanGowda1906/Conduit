#include <flutter/dart_project.h>
#include <flutter/flutter_view_controller.h>
#include <windows.h>
#include <sddl.h>
#include <shobjidl.h>

#include <algorithm>
#include <string>
#include <vector>

#include "flutter_window.h"
#include "utils.h"

namespace {

// The shell window of rust/host/src/shell (CLASS, COPY_TAG there).
constexpr wchar_t kShellClass[] = L"ConduitShell";
constexpr ULONG_PTR kCopyTag = 0x434E4454;
// The same as APP_ID there: one identity for the taskbar and notifications.
constexpr wchar_t kAppId[] = L"Conduit.Windows";

// Per user: another user's program in this session ("Run as") is another
// Conduit.
std::wstring MutexName() {
  std::wstring name = L"Local\\com.conduit.windows.workspace";
  HANDLE token = nullptr;
  if (!::OpenProcessToken(::GetCurrentProcess(), TOKEN_QUERY, &token)) return name;
  alignas(TOKEN_USER) BYTE buffer[sizeof(TOKEN_USER) + SECURITY_MAX_SID_SIZE];
  DWORD size = 0;
  LPWSTR sid = nullptr;
  if (::GetTokenInformation(token, TokenUser, buffer, sizeof(buffer), &size) &&
      ::ConvertSidToStringSidW(reinterpret_cast<TOKEN_USER *>(buffer)->User.Sid,
                               &sid)) {
    name += L".";
    name += sid;
    ::LocalFree(sid);
  }
  ::CloseHandle(token);
  return name;
}

std::wstring PathOfProcess(DWORD pid) {
  std::wstring path(32768, L'\0');
  DWORD length = static_cast<DWORD>(path.size());
  HANDLE process =
      ::OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
  if (process == nullptr) return L"";
  const BOOL ok =
      ::QueryFullProcessImageNameW(process, 0, path.data(), &length);
  ::CloseHandle(process);
  path.resize(ok ? length : 0);
  return path;
}

// Hands this start over to the running Conduit. Only what opens a page is
// passed on, and the files of "Send to" (everything after --send-to): above all
// never a pairing link, which holds a secret.
void HandOver(const std::vector<std::string> &arguments) {
  HWND shell = ::FindWindowW(kShellClass, nullptr);
  DWORD pid = 0;
  if (shell != nullptr) ::GetWindowThreadProcessId(shell, &pid);
  const std::wstring ours = PathOfProcess(::GetCurrentProcessId());
  // Any program can make a window with that class name.
  if (pid == 0 || ours.empty() ||
      ::CompareStringOrdinal(PathOfProcess(pid).c_str(), -1, ours.c_str(), -1,
                             TRUE) != CSTR_EQUAL) {
    // Still starting (or without its shell part): its window is enough.
    HWND window = ::FindWindowW(L"FLUTTER_RUNNER_WIN32_WINDOW", L"Conduit");
    if (window == nullptr) return;
    ::ShowWindow(window, ::IsIconic(window) ? SW_RESTORE : SW_SHOW);
    ::SetForegroundWindow(window);
    return;
  }
  std::string data;
  bool files = false;
  for (const auto &argument : arguments) {
    files = files || argument == "--send-to";
    if (files || argument.rfind("--open=", 0) == 0 ||
        argument.rfind("--task=", 0) == 0 ||
        argument.rfind("conduit://open/", 0) == 0) {
      data += argument;
      data += '\0';
    }
  }
  COPYDATASTRUCT copy = {kCopyTag, static_cast<DWORD>(data.size()),
                         data.data()};
  ::AllowSetForegroundWindow(pid);
  DWORD_PTR result = 0;
  ::SendMessageTimeoutW(shell, WM_COPYDATA, 0, reinterpret_cast<LPARAM>(&copy),
                        SMTO_ABORTIFHUNG, 3000, &result);
}

}  // namespace

int APIENTRY wWinMain(_In_ HINSTANCE instance, _In_opt_ HINSTANCE prev,
                      _In_ wchar_t *command_line, _In_ int show_command) {
  // Libraries come from Conduit's own folder and System32 only, never from the
  // current folder or PATH.
  ::SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_APPLICATION_DIR |
                             LOAD_LIBRARY_SEARCH_SYSTEM32);

  // Attach to console when present (e.g., 'flutter run') or create a
  // new console when running with a debugger.
  if (!::AttachConsole(ATTACH_PARENT_PROCESS) && ::IsDebuggerPresent()) {
    CreateAndAttachConsole();
  }

  // Initialize COM, so that it is available for use in the library and/or
  // plugins.
  ::CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);

  flutter::DartProject project(L"data");

  std::vector<std::string> command_line_arguments =
      GetCommandLineArguments();
  auto has_flag = [&](const char *flag) {
    return std::find(command_line_arguments.begin(),
                     command_line_arguments.end(),
                     flag) != command_line_arguments.end();
  };
  const bool toast_host = has_flag("--toast-host");
  const bool pcmode_host = has_flag("--pcmode-host");

  // One workspace per user: a second launch hands over to the first
  // (it may be hidden in the tray). The toast and PC Mode hosts are child
  // processes of the workspace and are exempt.
  HANDLE single_instance = nullptr;
  if (!toast_host && !pcmode_host) {
    single_instance =
        ::CreateMutexW(nullptr, TRUE, MutexName().c_str());
    if (single_instance != nullptr &&
        ::GetLastError() == ERROR_ALREADY_EXISTS) {
      HandOver(command_line_arguments);
      ::CloseHandle(single_instance);
      return EXIT_SUCCESS;
    }
  }

  ::SetCurrentProcessExplicitAppUserModelID(kAppId);

  project.set_dart_entrypoint_arguments(std::move(command_line_arguments));

  FlutterWindow window(project);
  Win32Window::Point origin(10, 10);
  Win32Window::Size size(1120, 740);
  const wchar_t *title = toast_host    ? L"Conduit Alerts"
                         : pcmode_host ? L"Conduit PC Mode"
                                       : L"Conduit";
  if (!window.Create(title, origin, size)) {
    return EXIT_FAILURE;
  }
  window.SetQuitOnClose(true);
  if (!toast_host && !pcmode_host) window.RestorePlacement();

  ::MSG msg;
  while (::GetMessage(&msg, nullptr, 0, 0)) {
    ::TranslateMessage(&msg);
    ::DispatchMessage(&msg);
  }

  ::CoUninitialize();
  if (single_instance != nullptr) ::CloseHandle(single_instance);
  return EXIT_SUCCESS;
}
