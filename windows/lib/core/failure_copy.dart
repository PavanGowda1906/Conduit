// Plain user copy for every FailureCode: what happened and what to do. The UI never shows ConduitFailure.detail.

import 'dart:async';

import 'package:flutter/foundation.dart';

import '../bridge/conduit_api.dart';

String failureTitle(FailureCode c) => switch (c) {
      FailureCode.notPaired => 'No phone is paired',
      FailureCode.phoneOffline => 'The phone is not connected',
      FailureCode.phoneBusy => 'The phone is busy',
      FailureCode.pairingFailed => 'Pairing failed',
      FailureCode.pairingTimeout => 'Pairing took too long',
      FailureCode.adbNotFound => 'adb is missing',
      FailureCode.adbUnauthorized => 'USB debugging is not allowed yet',
      FailureCode.permissionDenied => 'Not allowed',
      FailureCode.notFound => 'Not found',
      FailureCode.invalidArgument => 'That value is not valid',
      FailureCode.conflict => 'That conflicts with something',
      FailureCode.timeout => 'The phone did not answer in time',
      FailureCode.cancelled => 'Cancelled',
      FailureCode.unsupported => 'The phone cannot do that',
      FailureCode.hostUnavailable => 'Part of Conduit is not running',
      FailureCode.notSupported => 'Not available on this PC',
      FailureCode.internal => 'Something went wrong',
      FailureCode.usbRequired => 'This needs the USB cable',
      FailureCode.storageFull => 'Not enough free space',
      FailureCode.connectionFailed => 'The phone does not accept the connection',
    };

String failureHint(FailureCode c) => switch (c) {
      FailureCode.notPaired => 'Pair a phone in Settings > Phones.',
      FailureCode.phoneOffline => 'Plug the phone in with a USB cable, or put both on the same Wi-Fi.',
      FailureCode.phoneBusy => 'Wait a moment and try again.',
      FailureCode.pairingFailed => 'Check the code on the phone and try again.',
      FailureCode.pairingTimeout => 'Start pairing again and finish within two minutes.',
      FailureCode.adbNotFound => 'Reinstall Conduit; it brings its own adb.',
      FailureCode.adbUnauthorized => 'Unlock the phone and tap Allow on the USB debugging prompt.',
      FailureCode.permissionDenied => 'Check the permission on the phone, then try again.',
      FailureCode.notFound => 'It may have been moved or deleted. Refresh and try again.',
      FailureCode.invalidArgument => 'Check what you entered.',
      FailureCode.conflict => 'Pick another name or finish the other action first.',
      FailureCode.timeout => 'Check the connection and try again.',
      FailureCode.cancelled => '',
      FailureCode.unsupported => 'This phone or Android version does not support it.',
      FailureCode.hostUnavailable => 'Restart Conduit.',
      FailureCode.notSupported => 'This Windows version or build does not have it.',
      FailureCode.internal => 'Try again. If it keeps happening, copy diagnostics from Settings > About.',
      FailureCode.usbRequired => 'Plug the phone in, with USB debugging turned on, and try again.',
      FailureCode.storageFull => 'Free some space on the phone or on this PC and try again.',
      FailureCode.connectionFailed => 'If you unpaired this PC on the phone, forget the phone in Settings > Phones and pair again.',
    };

enum MessageTone { info, success, warning, error }

class AppMessage {
  const AppMessage(this.text, {this.tone = MessageTone.info, this.hint});

  final String text;
  final String? hint;
  final MessageTone tone;
}

/// One transient message line at the bottom of the window (results of actions, never phone content).
class Messenger extends ChangeNotifier {
  AppMessage? current;
  Timer? _timer;

  void show(AppMessage m, {Duration duration = const Duration(seconds: 4)}) {
    current = m;
    _timer?.cancel();
    _timer = Timer(duration, clear);
    notifyListeners();
  }

  void success(String text) => show(AppMessage(text, tone: MessageTone.success));

  void failure(ConduitFailure f) {
    if (f.code == FailureCode.cancelled) return;
    show(AppMessage(failureTitle(f.code), tone: MessageTone.error, hint: failureHint(f.code)), duration: const Duration(seconds: 6));
  }

  void clear() {
    _timer?.cancel();
    if (current == null) return;
    current = null;
    notifyListeners();
  }

  /// Runs [action]; shows [done] on success and the failure copy on a ConduitFailure. Returns success.
  Future<bool> run(Future<void> Function() action, {String? done}) async {
    try {
      await action();
      if (done != null) success(done);
      return true;
    } on ConduitFailure catch (f) {
      failure(f);
      return false;
    }
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }
}
