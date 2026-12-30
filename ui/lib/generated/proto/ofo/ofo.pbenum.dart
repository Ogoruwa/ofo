// This is a generated file - do not edit.
//
// Generated from ofo/ofo.proto.

// @dart = 3.3

// ignore_for_file: annotate_overrides, camel_case_types, comment_references
// ignore_for_file: constant_identifier_names
// ignore_for_file: curly_braces_in_flow_control_structures
// ignore_for_file: deprecated_member_use_from_same_package, library_prefixes
// ignore_for_file: non_constant_identifier_names, prefer_relative_imports

import 'dart:core' as $core;

import 'package:protobuf/protobuf.dart' as $pb;

class ArgType extends $pb.ProtobufEnum {
  static const ArgType ARG_TYPE_UNSPECIFIED =
      ArgType._(0, _omitEnumNames ? '' : 'ARG_TYPE_UNSPECIFIED');
  static const ArgType ARG_TYPE_STRING = ArgType._(1, _omitEnumNames ? '' : 'ARG_TYPE_STRING');
  static const ArgType ARG_TYPE_INT = ArgType._(2, _omitEnumNames ? '' : 'ARG_TYPE_INT');
  static const ArgType ARG_TYPE_BOOL = ArgType._(3, _omitEnumNames ? '' : 'ARG_TYPE_BOOL');
  static const ArgType ARG_TYPE_BYTES = ArgType._(4, _omitEnumNames ? '' : 'ARG_TYPE_BYTES');
  static const ArgType ARG_TYPE_CHOICE = ArgType._(5, _omitEnumNames ? '' : 'ARG_TYPE_CHOICE');

  static const $core.List<ArgType> values = <ArgType>[
    ARG_TYPE_UNSPECIFIED,
    ARG_TYPE_STRING,
    ARG_TYPE_INT,
    ARG_TYPE_BOOL,
    ARG_TYPE_BYTES,
    ARG_TYPE_CHOICE,
  ];

  static final $core.List<ArgType?> _byValue = $pb.ProtobufEnum.$_initByValueList(values, 5);
  static ArgType? valueOf($core.int value) =>
      value < 0 || value >= _byValue.length ? null : _byValue[value];

  const ArgType._(super.value, super.name);
}

class AuthMethod extends $pb.ProtobufEnum {
  static const AuthMethod AUTH_METHOD_UNSPECIFIED =
      AuthMethod._(0, _omitEnumNames ? '' : 'AUTH_METHOD_UNSPECIFIED');
  static const AuthMethod AUTH_METHOD_VOICE =
      AuthMethod._(1, _omitEnumNames ? '' : 'AUTH_METHOD_VOICE');
  static const AuthMethod AUTH_METHOD_PASSWORD =
      AuthMethod._(2, _omitEnumNames ? '' : 'AUTH_METHOD_PASSWORD');
  static const AuthMethod AUTH_METHOD_DEVICE_UNLOCK =
      AuthMethod._(3, _omitEnumNames ? '' : 'AUTH_METHOD_DEVICE_UNLOCK');

  static const $core.List<AuthMethod> values = <AuthMethod>[
    AUTH_METHOD_UNSPECIFIED,
    AUTH_METHOD_VOICE,
    AUTH_METHOD_PASSWORD,
    AUTH_METHOD_DEVICE_UNLOCK,
  ];

  static final $core.List<AuthMethod?> _byValue = $pb.ProtobufEnum.$_initByValueList(values, 3);
  static AuthMethod? valueOf($core.int value) =>
      value < 0 || value >= _byValue.length ? null : _byValue[value];

  const AuthMethod._(super.value, super.name);
}

class Origin extends $pb.ProtobufEnum {
  static const Origin ORIGIN_UNSPECIFIED = Origin._(0, _omitEnumNames ? '' : 'ORIGIN_UNSPECIFIED');
  static const Origin ORIGIN_TEXT = Origin._(1, _omitEnumNames ? '' : 'ORIGIN_TEXT');
  static const Origin ORIGIN_VOICE = Origin._(2, _omitEnumNames ? '' : 'ORIGIN_VOICE');
  static const Origin ORIGIN_QUICK_ACTION =
      Origin._(3, _omitEnumNames ? '' : 'ORIGIN_QUICK_ACTION');
  static const Origin ORIGIN_AUTOMATION = Origin._(4, _omitEnumNames ? '' : 'ORIGIN_AUTOMATION');

  static const $core.List<Origin> values = <Origin>[
    ORIGIN_UNSPECIFIED,
    ORIGIN_TEXT,
    ORIGIN_VOICE,
    ORIGIN_QUICK_ACTION,
    ORIGIN_AUTOMATION,
  ];

  static final $core.List<Origin?> _byValue = $pb.ProtobufEnum.$_initByValueList(values, 4);
  static Origin? valueOf($core.int value) =>
      value < 0 || value >= _byValue.length ? null : _byValue[value];

  const Origin._(super.value, super.name);
}

class ChallengeKind extends $pb.ProtobufEnum {
  static const ChallengeKind CHALLENGE_KIND_UNSPECIFIED =
      ChallengeKind._(0, _omitEnumNames ? '' : 'CHALLENGE_KIND_UNSPECIFIED');
  static const ChallengeKind CHALLENGE_KIND_CONFIRM =
      ChallengeKind._(1, _omitEnumNames ? '' : 'CHALLENGE_KIND_CONFIRM');
  static const ChallengeKind CHALLENGE_KIND_OTP_STANDARD =
      ChallengeKind._(2, _omitEnumNames ? '' : 'CHALLENGE_KIND_OTP_STANDARD');
  static const ChallengeKind CHALLENGE_KIND_OTP_ELEVATED =
      ChallengeKind._(3, _omitEnumNames ? '' : 'CHALLENGE_KIND_OTP_ELEVATED');

  static const $core.List<ChallengeKind> values = <ChallengeKind>[
    CHALLENGE_KIND_UNSPECIFIED,
    CHALLENGE_KIND_CONFIRM,
    CHALLENGE_KIND_OTP_STANDARD,
    CHALLENGE_KIND_OTP_ELEVATED,
  ];

  static final $core.List<ChallengeKind?> _byValue = $pb.ProtobufEnum.$_initByValueList(values, 3);
  static ChallengeKind? valueOf($core.int value) =>
      value < 0 || value >= _byValue.length ? null : _byValue[value];

  const ChallengeKind._(super.value, super.name);
}

class ProgressState extends $pb.ProtobufEnum {
  static const ProgressState PROGRESS_STATE_UNSPECIFIED =
      ProgressState._(0, _omitEnumNames ? '' : 'PROGRESS_STATE_UNSPECIFIED');
  static const ProgressState PROGRESS_STATE_ACCEPTED =
      ProgressState._(1, _omitEnumNames ? '' : 'PROGRESS_STATE_ACCEPTED');
  static const ProgressState PROGRESS_STATE_RUNNING =
      ProgressState._(2, _omitEnumNames ? '' : 'PROGRESS_STATE_RUNNING');
  static const ProgressState PROGRESS_STATE_STILL_RUNNING =
      ProgressState._(3, _omitEnumNames ? '' : 'PROGRESS_STATE_STILL_RUNNING');

  static const $core.List<ProgressState> values = <ProgressState>[
    PROGRESS_STATE_UNSPECIFIED,
    PROGRESS_STATE_ACCEPTED,
    PROGRESS_STATE_RUNNING,
    PROGRESS_STATE_STILL_RUNNING,
  ];

  static final $core.List<ProgressState?> _byValue = $pb.ProtobufEnum.$_initByValueList(values, 3);
  static ProgressState? valueOf($core.int value) =>
      value < 0 || value >= _byValue.length ? null : _byValue[value];

  const ProgressState._(super.value, super.name);
}

class Status extends $pb.ProtobufEnum {
  static const Status STATUS_UNSPECIFIED = Status._(0, _omitEnumNames ? '' : 'STATUS_UNSPECIFIED');
  static const Status STATUS_OK = Status._(1, _omitEnumNames ? '' : 'STATUS_OK');
  static const Status STATUS_FAILED = Status._(2, _omitEnumNames ? '' : 'STATUS_FAILED');
  static const Status STATUS_DENIED = Status._(3, _omitEnumNames ? '' : 'STATUS_DENIED');
  static const Status STATUS_CANCELLED = Status._(4, _omitEnumNames ? '' : 'STATUS_CANCELLED');
  static const Status STATUS_TIMED_OUT = Status._(5, _omitEnumNames ? '' : 'STATUS_TIMED_OUT');
  static const Status STATUS_KILLED = Status._(6, _omitEnumNames ? '' : 'STATUS_KILLED');
  static const Status STATUS_KILL_PENDING_NON_INTERRUPTIBLE =
      Status._(7, _omitEnumNames ? '' : 'STATUS_KILL_PENDING_NON_INTERRUPTIBLE');

  static const $core.List<Status> values = <Status>[
    STATUS_UNSPECIFIED,
    STATUS_OK,
    STATUS_FAILED,
    STATUS_DENIED,
    STATUS_CANCELLED,
    STATUS_TIMED_OUT,
    STATUS_KILLED,
    STATUS_KILL_PENDING_NON_INTERRUPTIBLE,
  ];

  static final $core.List<Status?> _byValue = $pb.ProtobufEnum.$_initByValueList(values, 7);
  static Status? valueOf($core.int value) =>
      value < 0 || value >= _byValue.length ? null : _byValue[value];

  const Status._(super.value, super.name);
}

class ErrorCode extends $pb.ProtobufEnum {
  static const ErrorCode ERROR_CODE_UNSPECIFIED =
      ErrorCode._(0, _omitEnumNames ? '' : 'ERROR_CODE_UNSPECIFIED');
  static const ErrorCode ERROR_CODE_UNSUPPORTED_VERSION =
      ErrorCode._(1, _omitEnumNames ? '' : 'ERROR_CODE_UNSUPPORTED_VERSION');
  static const ErrorCode ERROR_CODE_UNKNOWN_CAPABILITY =
      ErrorCode._(2, _omitEnumNames ? '' : 'ERROR_CODE_UNKNOWN_CAPABILITY');
  static const ErrorCode ERROR_CODE_INVALID_ARGS =
      ErrorCode._(3, _omitEnumNames ? '' : 'ERROR_CODE_INVALID_ARGS');
  static const ErrorCode ERROR_CODE_DENIED =
      ErrorCode._(4, _omitEnumNames ? '' : 'ERROR_CODE_DENIED');
  static const ErrorCode ERROR_CODE_STALE_TOKEN =
      ErrorCode._(5, _omitEnumNames ? '' : 'ERROR_CODE_STALE_TOKEN');
  static const ErrorCode ERROR_CODE_BUSY = ErrorCode._(6, _omitEnumNames ? '' : 'ERROR_CODE_BUSY');
  static const ErrorCode ERROR_CODE_CHALLENGE_EXPIRED =
      ErrorCode._(7, _omitEnumNames ? '' : 'ERROR_CODE_CHALLENGE_EXPIRED');
  static const ErrorCode ERROR_CODE_BAD_OTP =
      ErrorCode._(8, _omitEnumNames ? '' : 'ERROR_CODE_BAD_OTP');
  static const ErrorCode ERROR_CODE_LOCKED_OUT =
      ErrorCode._(9, _omitEnumNames ? '' : 'ERROR_CODE_LOCKED_OUT');
  static const ErrorCode ERROR_CODE_KILLED =
      ErrorCode._(10, _omitEnumNames ? '' : 'ERROR_CODE_KILLED');
  static const ErrorCode ERROR_CODE_NEEDS_UNLOCK =
      ErrorCode._(11, _omitEnumNames ? '' : 'ERROR_CODE_NEEDS_UNLOCK');

  static const $core.List<ErrorCode> values = <ErrorCode>[
    ERROR_CODE_UNSPECIFIED,
    ERROR_CODE_UNSUPPORTED_VERSION,
    ERROR_CODE_UNKNOWN_CAPABILITY,
    ERROR_CODE_INVALID_ARGS,
    ERROR_CODE_DENIED,
    ERROR_CODE_STALE_TOKEN,
    ERROR_CODE_BUSY,
    ERROR_CODE_CHALLENGE_EXPIRED,
    ERROR_CODE_BAD_OTP,
    ERROR_CODE_LOCKED_OUT,
    ERROR_CODE_KILLED,
    ERROR_CODE_NEEDS_UNLOCK,
  ];

  static final $core.List<ErrorCode?> _byValue = $pb.ProtobufEnum.$_initByValueList(values, 11);
  static ErrorCode? valueOf($core.int value) =>
      value < 0 || value >= _byValue.length ? null : _byValue[value];

  const ErrorCode._(super.value, super.name);
}

const $core.bool _omitEnumNames = $core.bool.fromEnvironment('protobuf.omit_enum_names');
