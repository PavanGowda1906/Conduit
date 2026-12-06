#include <flutter/dart_project.h>
#include <flutter/flutter_view_controller.h>
#include <windows.h>

#include <algorithm>

#include "flutter_window.h"
#include "utils.h"

int APIENTRY wWinMain(_In_ HINSTANCE instance, _In_opt_ HINSTANCE prev,
                      _In_ wchar_t *command_line, _In_ int show_command) {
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

  // One workspace per user session: a second launch brings the first forward
  // (it may be hidden in the tray). The toast and PC Mode hosts are child
  // processes of the workspace and are exempt.
  HANDLE single_instance = nullptr;
  if (!toast_host && !pcmode_host) {
    single_instance =
        ::CreateMutexW(nullptr, TRUE, L"Local\\com.conduit.windows.workspace");
    if (single_instance != nullptr &&
        ::GetLastError() == ERROR_ALREADY_EXISTS) {
      HWND existing =
          ::FindWindowW(L"FLUTTER_RUNNER_WIN32_WINDOW", L"Conduit");
      if (existing != nullptr) {
        ::ShowWindow(existing, SW_SHOW);
        if (::IsIconic(existing)) ::ShowWindow(existing, SW_RESTORE);
        ::SetForegroundWindow(existing);
      }
      ::CloseHandle(single_instance);
      return EXIT_SUCCESS;
    }
  }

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

  ::MSG msg;
  while (::GetMessage(&msg, nullptr, 0, 0)) {
    ::TranslateMessage(&msg);
    ::DispatchMessage(&msg);
  }

  ::CoUninitialize();
  if (single_instance != nullptr) ::CloseHandle(single_instance);
  return EXIT_SUCCESS;
}
