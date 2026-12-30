// This is a generated file - do not edit.
//
// Generated from ofo/ofo.proto.

// @dart = 3.3

// ignore_for_file: annotate_overrides, camel_case_types, comment_references
// ignore_for_file: constant_identifier_names
// ignore_for_file: curly_braces_in_flow_control_structures
// ignore_for_file: deprecated_member_use_from_same_package, library_prefixes
// ignore_for_file: non_constant_identifier_names, prefer_relative_imports
// ignore_for_file: unused_import

import 'dart:convert' as $convert;
import 'dart:core' as $core;
import 'dart:typed_data' as $typed_data;

@$core.Deprecated('Use argTypeDescriptor instead')
const ArgType$json = {
  '1': 'ArgType',
  '2': [
    {'1': 'ARG_TYPE_UNSPECIFIED', '2': 0},
    {'1': 'ARG_TYPE_STRING', '2': 1},
    {'1': 'ARG_TYPE_INT', '2': 2},
    {'1': 'ARG_TYPE_BOOL', '2': 3},
    {'1': 'ARG_TYPE_BYTES', '2': 4},
    {'1': 'ARG_TYPE_CHOICE', '2': 5},
  ],
};

/// Descriptor for `ArgType`. Decode as a `google.protobuf.EnumDescriptorProto`.
final $typed_data.Uint8List argTypeDescriptor = $convert
    .base64Decode('CgdBcmdUeXBlEhgKFEFSR19UWVBFX1VOU1BFQ0lGSUVEEAASEwoPQVJHX1RZUEVfU1RSSU5HEA'
        'ESEAoMQVJHX1RZUEVfSU5UEAISEQoNQVJHX1RZUEVfQk9PTBADEhIKDkFSR19UWVBFX0JZVEVT'
        'EAQSEwoPQVJHX1RZUEVfQ0hPSUNFEAU=');

@$core.Deprecated('Use authMethodDescriptor instead')
const AuthMethod$json = {
  '1': 'AuthMethod',
  '2': [
    {'1': 'AUTH_METHOD_UNSPECIFIED', '2': 0},
    {'1': 'AUTH_METHOD_VOICE', '2': 1},
    {'1': 'AUTH_METHOD_PASSWORD', '2': 2},
    {'1': 'AUTH_METHOD_DEVICE_UNLOCK', '2': 3},
  ],
};

/// Descriptor for `AuthMethod`. Decode as a `google.protobuf.EnumDescriptorProto`.
final $typed_data.Uint8List authMethodDescriptor = $convert
    .base64Decode('CgpBdXRoTWV0aG9kEhsKF0FVVEhfTUVUSE9EX1VOU1BFQ0lGSUVEEAASFQoRQVVUSF9NRVRIT0'
        'RfVk9JQ0UQARIYChRBVVRIX01FVEhPRF9QQVNTV09SRBACEh0KGUFVVEhfTUVUSE9EX0RFVklD'
        'RV9VTkxPQ0sQAw==');

@$core.Deprecated('Use originDescriptor instead')
const Origin$json = {
  '1': 'Origin',
  '2': [
    {'1': 'ORIGIN_UNSPECIFIED', '2': 0},
    {'1': 'ORIGIN_TEXT', '2': 1},
    {'1': 'ORIGIN_VOICE', '2': 2},
    {'1': 'ORIGIN_QUICK_ACTION', '2': 3},
    {'1': 'ORIGIN_AUTOMATION', '2': 4},
  ],
};

/// Descriptor for `Origin`. Decode as a `google.protobuf.EnumDescriptorProto`.
final $typed_data.Uint8List originDescriptor = $convert
    .base64Decode('CgZPcmlnaW4SFgoST1JJR0lOX1VOU1BFQ0lGSUVEEAASDwoLT1JJR0lOX1RFWFQQARIQCgxPUk'
        'lHSU5fVk9JQ0UQAhIXChNPUklHSU5fUVVJQ0tfQUNUSU9OEAMSFQoRT1JJR0lOX0FVVE9NQVRJ'
        'T04QBA==');

@$core.Deprecated('Use challengeKindDescriptor instead')
const ChallengeKind$json = {
  '1': 'ChallengeKind',
  '2': [
    {'1': 'CHALLENGE_KIND_UNSPECIFIED', '2': 0},
    {'1': 'CHALLENGE_KIND_CONFIRM', '2': 1},
    {'1': 'CHALLENGE_KIND_OTP_STANDARD', '2': 2},
    {'1': 'CHALLENGE_KIND_OTP_ELEVATED', '2': 3},
  ],
};

/// Descriptor for `ChallengeKind`. Decode as a `google.protobuf.EnumDescriptorProto`.
final $typed_data.Uint8List challengeKindDescriptor = $convert
    .base64Decode('Cg1DaGFsbGVuZ2VLaW5kEh4KGkNIQUxMRU5HRV9LSU5EX1VOU1BFQ0lGSUVEEAASGgoWQ0hBTE'
        'xFTkdFX0tJTkRfQ09ORklSTRABEh8KG0NIQUxMRU5HRV9LSU5EX09UUF9TVEFOREFSRBACEh8K'
        'G0NIQUxMRU5HRV9LSU5EX09UUF9FTEVWQVRFRBAD');

@$core.Deprecated('Use progressStateDescriptor instead')
const ProgressState$json = {
  '1': 'ProgressState',
  '2': [
    {'1': 'PROGRESS_STATE_UNSPECIFIED', '2': 0},
    {'1': 'PROGRESS_STATE_ACCEPTED', '2': 1},
    {'1': 'PROGRESS_STATE_RUNNING', '2': 2},
    {'1': 'PROGRESS_STATE_STILL_RUNNING', '2': 3},
  ],
};

/// Descriptor for `ProgressState`. Decode as a `google.protobuf.EnumDescriptorProto`.
final $typed_data.Uint8List progressStateDescriptor = $convert
    .base64Decode('Cg1Qcm9ncmVzc1N0YXRlEh4KGlBST0dSRVNTX1NUQVRFX1VOU1BFQ0lGSUVEEAASGwoXUFJPR1'
        'JFU1NfU1RBVEVfQUNDRVBURUQQARIaChZQUk9HUkVTU19TVEFURV9SVU5OSU5HEAISIAocUFJP'
        'R1JFU1NfU1RBVEVfU1RJTExfUlVOTklORxAD');

@$core.Deprecated('Use statusDescriptor instead')
const Status$json = {
  '1': 'Status',
  '2': [
    {'1': 'STATUS_UNSPECIFIED', '2': 0},
    {'1': 'STATUS_OK', '2': 1},
    {'1': 'STATUS_FAILED', '2': 2},
    {'1': 'STATUS_DENIED', '2': 3},
    {'1': 'STATUS_CANCELLED', '2': 4},
    {'1': 'STATUS_TIMED_OUT', '2': 5},
    {'1': 'STATUS_KILLED', '2': 6},
    {'1': 'STATUS_KILL_PENDING_NON_INTERRUPTIBLE', '2': 7},
  ],
};

/// Descriptor for `Status`. Decode as a `google.protobuf.EnumDescriptorProto`.
final $typed_data.Uint8List statusDescriptor = $convert
    .base64Decode('CgZTdGF0dXMSFgoSU1RBVFVTX1VOU1BFQ0lGSUVEEAASDQoJU1RBVFVTX09LEAESEQoNU1RBVF'
        'VTX0ZBSUxFRBACEhEKDVNUQVRVU19ERU5JRUQQAxIUChBTVEFUVVNfQ0FOQ0VMTEVEEAQSFAoQ'
        'U1RBVFVTX1RJTUVEX09VVBAFEhEKDVNUQVRVU19LSUxMRUQQBhIpCiVTVEFUVVNfS0lMTF9QRU'
        '5ESU5HX05PTl9JTlRFUlJVUFRJQkxFEAc=');

@$core.Deprecated('Use errorCodeDescriptor instead')
const ErrorCode$json = {
  '1': 'ErrorCode',
  '2': [
    {'1': 'ERROR_CODE_UNSPECIFIED', '2': 0},
    {'1': 'ERROR_CODE_UNSUPPORTED_VERSION', '2': 1},
    {'1': 'ERROR_CODE_UNKNOWN_CAPABILITY', '2': 2},
    {'1': 'ERROR_CODE_INVALID_ARGS', '2': 3},
    {'1': 'ERROR_CODE_DENIED', '2': 4},
    {'1': 'ERROR_CODE_STALE_TOKEN', '2': 5},
    {'1': 'ERROR_CODE_BUSY', '2': 6},
    {'1': 'ERROR_CODE_CHALLENGE_EXPIRED', '2': 7},
    {'1': 'ERROR_CODE_BAD_OTP', '2': 8},
    {'1': 'ERROR_CODE_LOCKED_OUT', '2': 9},
    {'1': 'ERROR_CODE_KILLED', '2': 10},
    {'1': 'ERROR_CODE_NEEDS_UNLOCK', '2': 11},
  ],
};

/// Descriptor for `ErrorCode`. Decode as a `google.protobuf.EnumDescriptorProto`.
final $typed_data.Uint8List errorCodeDescriptor = $convert
    .base64Decode('CglFcnJvckNvZGUSGgoWRVJST1JfQ09ERV9VTlNQRUNJRklFRBAAEiIKHkVSUk9SX0NPREVfVU'
        '5TVVBQT1JURURfVkVSU0lPThABEiEKHUVSUk9SX0NPREVfVU5LTk9XTl9DQVBBQklMSVRZEAIS'
        'GwoXRVJST1JfQ09ERV9JTlZBTElEX0FSR1MQAxIVChFFUlJPUl9DT0RFX0RFTklFRBAEEhoKFk'
        'VSUk9SX0NPREVfU1RBTEVfVE9LRU4QBRITCg9FUlJPUl9DT0RFX0JVU1kQBhIgChxFUlJPUl9D'
        'T0RFX0NIQUxMRU5HRV9FWFBJUkVEEAcSFgoSRVJST1JfQ09ERV9CQURfT1RQEAgSGQoVRVJST1'
        'JfQ09ERV9MT0NLRURfT1VUEAkSFQoRRVJST1JfQ09ERV9LSUxMRUQQChIbChdFUlJPUl9DT0RF'
        'X05FRURTX1VOTE9DSxAL');

@$core.Deprecated('Use frameDescriptor instead')
const Frame$json = {
  '1': 'Frame',
  '2': [
    {'1': 'freshness_token', '3': 1, '4': 1, '5': 12, '9': 1, '10': 'freshnessToken', '17': true},
    {'1': 'hello', '3': 10, '4': 1, '5': 11, '6': '.ofo.v1.Hello', '9': 0, '10': 'hello'},
    {
      '1': 'capability_list_request',
      '3': 11,
      '4': 1,
      '5': 11,
      '6': '.ofo.v1.CapabilityListRequest',
      '9': 0,
      '10': 'capabilityListRequest'
    },
    {
      '1': 'capability_list',
      '3': 12,
      '4': 1,
      '5': 11,
      '6': '.ofo.v1.CapabilityList',
      '9': 0,
      '10': 'capabilityList'
    },
    {'1': 'command', '3': 13, '4': 1, '5': 11, '6': '.ofo.v1.Command', '9': 0, '10': 'command'},
    {'1': 'plan', '3': 14, '4': 1, '5': 11, '6': '.ofo.v1.Plan', '9': 0, '10': 'plan'},
    {
      '1': 'confirmation_request',
      '3': 15,
      '4': 1,
      '5': 11,
      '6': '.ofo.v1.ConfirmationRequest',
      '9': 0,
      '10': 'confirmationRequest'
    },
    {
      '1': 'confirmation_reply',
      '3': 16,
      '4': 1,
      '5': 11,
      '6': '.ofo.v1.ConfirmationReply',
      '9': 0,
      '10': 'confirmationReply'
    },
    {'1': 'progress', '3': 17, '4': 1, '5': 11, '6': '.ofo.v1.Progress', '9': 0, '10': 'progress'},
    {'1': 'result', '3': 18, '4': 1, '5': 11, '6': '.ofo.v1.Result', '9': 0, '10': 'result'},
    {'1': 'error', '3': 19, '4': 1, '5': 11, '6': '.ofo.v1.Error', '9': 0, '10': 'error'},
    {'1': 'cancel', '3': 20, '4': 1, '5': 11, '6': '.ofo.v1.Cancel', '9': 0, '10': 'cancel'},
    {'1': 'event', '3': 21, '4': 1, '5': 11, '6': '.ofo.v1.Event', '9': 0, '10': 'event'},
    {
      '1': 'token_refresh',
      '3': 22,
      '4': 1,
      '5': 11,
      '6': '.ofo.v1.TokenRefresh',
      '9': 0,
      '10': 'tokenRefresh'
    },
    {'1': 'ping', '3': 23, '4': 1, '5': 11, '6': '.ofo.v1.Ping', '9': 0, '10': 'ping'},
    {'1': 'pong', '3': 24, '4': 1, '5': 11, '6': '.ofo.v1.Pong', '9': 0, '10': 'pong'},
    {
      '1': 'policy_query_request',
      '3': 25,
      '4': 1,
      '5': 11,
      '6': '.ofo.v1.PolicyQueryRequest',
      '9': 0,
      '10': 'policyQueryRequest'
    },
    {
      '1': 'policy_query_response',
      '3': 26,
      '4': 1,
      '5': 11,
      '6': '.ofo.v1.PolicyQueryResponse',
      '9': 0,
      '10': 'policyQueryResponse'
    },
    {
      '1': 'sas_commit',
      '3': 30,
      '4': 1,
      '5': 11,
      '6': '.ofo.v1.SasCommit',
      '9': 0,
      '10': 'sasCommit'
    },
    {
      '1': 'sas_reveal_target',
      '3': 31,
      '4': 1,
      '5': 11,
      '6': '.ofo.v1.SasRevealTarget',
      '9': 0,
      '10': 'sasRevealTarget'
    },
    {
      '1': 'sas_reveal_controller',
      '3': 32,
      '4': 1,
      '5': 11,
      '6': '.ofo.v1.SasRevealController',
      '9': 0,
      '10': 'sasRevealController'
    },
    {
      '1': 'pairing_confirm',
      '3': 33,
      '4': 1,
      '5': 11,
      '6': '.ofo.v1.PairingConfirm',
      '9': 0,
      '10': 'pairingConfirm'
    },
  ],
  '8': [
    {'1': 'body'},
    {'1': '_freshness_token'},
  ],
};

/// Descriptor for `Frame`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List frameDescriptor = $convert
    .base64Decode('CgVGcmFtZRIsCg9mcmVzaG5lc3NfdG9rZW4YASABKAxIAVIOZnJlc2huZXNzVG9rZW6IAQESJQ'
        'oFaGVsbG8YCiABKAsyDS5vZm8udjEuSGVsbG9IAFIFaGVsbG8SVwoXY2FwYWJpbGl0eV9saXN0'
        'X3JlcXVlc3QYCyABKAsyHS5vZm8udjEuQ2FwYWJpbGl0eUxpc3RSZXF1ZXN0SABSFWNhcGFiaW'
        'xpdHlMaXN0UmVxdWVzdBJBCg9jYXBhYmlsaXR5X2xpc3QYDCABKAsyFi5vZm8udjEuQ2FwYWJp'
        'bGl0eUxpc3RIAFIOY2FwYWJpbGl0eUxpc3QSKwoHY29tbWFuZBgNIAEoCzIPLm9mby52MS5Db2'
        '1tYW5kSABSB2NvbW1hbmQSIgoEcGxhbhgOIAEoCzIMLm9mby52MS5QbGFuSABSBHBsYW4SUAoU'
        'Y29uZmlybWF0aW9uX3JlcXVlc3QYDyABKAsyGy5vZm8udjEuQ29uZmlybWF0aW9uUmVxdWVzdE'
        'gAUhNjb25maXJtYXRpb25SZXF1ZXN0EkoKEmNvbmZpcm1hdGlvbl9yZXBseRgQIAEoCzIZLm9m'
        'by52MS5Db25maXJtYXRpb25SZXBseUgAUhFjb25maXJtYXRpb25SZXBseRIuCghwcm9ncmVzcx'
        'gRIAEoCzIQLm9mby52MS5Qcm9ncmVzc0gAUghwcm9ncmVzcxIoCgZyZXN1bHQYEiABKAsyDi5v'
        'Zm8udjEuUmVzdWx0SABSBnJlc3VsdBIlCgVlcnJvchgTIAEoCzINLm9mby52MS5FcnJvckgAUg'
        'VlcnJvchIoCgZjYW5jZWwYFCABKAsyDi5vZm8udjEuQ2FuY2VsSABSBmNhbmNlbBIlCgVldmVu'
        'dBgVIAEoCzINLm9mby52MS5FdmVudEgAUgVldmVudBI7Cg10b2tlbl9yZWZyZXNoGBYgASgLMh'
        'Qub2ZvLnYxLlRva2VuUmVmcmVzaEgAUgx0b2tlblJlZnJlc2gSIgoEcGluZxgXIAEoCzIMLm9m'
        'by52MS5QaW5nSABSBHBpbmcSIgoEcG9uZxgYIAEoCzIMLm9mby52MS5Qb25nSABSBHBvbmcSTg'
        'oUcG9saWN5X3F1ZXJ5X3JlcXVlc3QYGSABKAsyGi5vZm8udjEuUG9saWN5UXVlcnlSZXF1ZXN0'
        'SABSEnBvbGljeVF1ZXJ5UmVxdWVzdBJRChVwb2xpY3lfcXVlcnlfcmVzcG9uc2UYGiABKAsyGy'
        '5vZm8udjEuUG9saWN5UXVlcnlSZXNwb25zZUgAUhNwb2xpY3lRdWVyeVJlc3BvbnNlEjIKCnNh'
        'c19jb21taXQYHiABKAsyES5vZm8udjEuU2FzQ29tbWl0SABSCXNhc0NvbW1pdBJFChFzYXNfcm'
        'V2ZWFsX3RhcmdldBgfIAEoCzIXLm9mby52MS5TYXNSZXZlYWxUYXJnZXRIAFIPc2FzUmV2ZWFs'
        'VGFyZ2V0ElEKFXNhc19yZXZlYWxfY29udHJvbGxlchggIAEoCzIbLm9mby52MS5TYXNSZXZlYW'
        'xDb250cm9sbGVySABSE3Nhc1JldmVhbENvbnRyb2xsZXISQQoPcGFpcmluZ19jb25maXJtGCEg'
        'ASgLMhYub2ZvLnYxLlBhaXJpbmdDb25maXJtSABSDnBhaXJpbmdDb25maXJtQgYKBGJvZHlCEg'
        'oQX2ZyZXNobmVzc190b2tlbg==');

@$core.Deprecated('Use helloDescriptor instead')
const Hello$json = {
  '1': 'Hello',
  '2': [
    {'1': 'protocol_version', '3': 1, '4': 1, '5': 13, '10': 'protocolVersion'},
    {'1': 'manifest_hash', '3': 2, '4': 1, '5': 12, '10': 'manifestHash'},
    {'1': 'controller', '3': 3, '4': 1, '5': 8, '10': 'controller'},
    {'1': 'target', '3': 4, '4': 1, '5': 8, '10': 'target'},
  ],
};

/// Descriptor for `Hello`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List helloDescriptor = $convert
    .base64Decode('CgVIZWxsbxIpChBwcm90b2NvbF92ZXJzaW9uGAEgASgNUg9wcm90b2NvbFZlcnNpb24SIwoNbW'
        'FuaWZlc3RfaGFzaBgCIAEoDFIMbWFuaWZlc3RIYXNoEh4KCmNvbnRyb2xsZXIYAyABKAhSCmNv'
        'bnRyb2xsZXISFgoGdGFyZ2V0GAQgASgIUgZ0YXJnZXQ=');

@$core.Deprecated('Use capabilityListRequestDescriptor instead')
const CapabilityListRequest$json = {
  '1': 'CapabilityListRequest',
};

/// Descriptor for `CapabilityListRequest`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List capabilityListRequestDescriptor =
    $convert.base64Decode('ChVDYXBhYmlsaXR5TGlzdFJlcXVlc3Q=');

@$core.Deprecated('Use capabilityListDescriptor instead')
const CapabilityList$json = {
  '1': 'CapabilityList',
  '2': [
    {'1': 'capabilities', '3': 1, '4': 3, '5': 11, '6': '.ofo.v1.Capability', '10': 'capabilities'},
  ],
};

/// Descriptor for `CapabilityList`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List capabilityListDescriptor = $convert
    .base64Decode('Cg5DYXBhYmlsaXR5TGlzdBI2CgxjYXBhYmlsaXRpZXMYASADKAsyEi5vZm8udjEuQ2FwYWJpbG'
        'l0eVIMY2FwYWJpbGl0aWVz');

@$core.Deprecated('Use policyQueryRequestDescriptor instead')
const PolicyQueryRequest$json = {
  '1': 'PolicyQueryRequest',
};

/// Descriptor for `PolicyQueryRequest`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List policyQueryRequestDescriptor =
    $convert.base64Decode('ChJQb2xpY3lRdWVyeVJlcXVlc3Q=');

@$core.Deprecated('Use policyGrantEntryDescriptor instead')
const PolicyGrantEntry$json = {
  '1': 'PolicyGrantEntry',
  '2': [
    {'1': 'capability', '3': 1, '4': 1, '5': 9, '10': 'capability'},
    {'1': 'grant', '3': 2, '4': 1, '5': 9, '10': 'grant'},
  ],
};

/// Descriptor for `PolicyGrantEntry`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List policyGrantEntryDescriptor = $convert
    .base64Decode('ChBQb2xpY3lHcmFudEVudHJ5Eh4KCmNhcGFiaWxpdHkYASABKAlSCmNhcGFiaWxpdHkSFAoFZ3'
        'JhbnQYAiABKAlSBWdyYW50');

@$core.Deprecated('Use policyQueryResponseDescriptor instead')
const PolicyQueryResponse$json = {
  '1': 'PolicyQueryResponse',
  '2': [
    {'1': 'grants', '3': 1, '4': 3, '5': 11, '6': '.ofo.v1.PolicyGrantEntry', '10': 'grants'},
  ],
};

/// Descriptor for `PolicyQueryResponse`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List policyQueryResponseDescriptor = $convert
    .base64Decode('ChNQb2xpY3lRdWVyeVJlc3BvbnNlEjAKBmdyYW50cxgBIAMoCzIYLm9mby52MS5Qb2xpY3lHcm'
        'FudEVudHJ5UgZncmFudHM=');

@$core.Deprecated('Use capabilityDescriptor instead')
const Capability$json = {
  '1': 'Capability',
  '2': [
    {'1': 'id', '3': 1, '4': 1, '5': 9, '10': 'id'},
    {'1': 'tier', '3': 2, '4': 1, '5': 13, '10': 'tier'},
    {'1': 'timeout_ms', '3': 3, '4': 1, '5': 13, '10': 'timeoutMs'},
    {'1': 'interruptible', '3': 4, '4': 1, '5': 8, '10': 'interruptible'},
    {'1': 'args', '3': 5, '4': 3, '5': 11, '6': '.ofo.v1.ArgSpec', '10': 'args'},
    {'1': 'utterance_templates', '3': 6, '4': 3, '5': 9, '10': 'utteranceTemplates'},
  ],
};

/// Descriptor for `Capability`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List capabilityDescriptor = $convert
    .base64Decode('CgpDYXBhYmlsaXR5Eg4KAmlkGAEgASgJUgJpZBISCgR0aWVyGAIgASgNUgR0aWVyEh0KCnRpbW'
        'VvdXRfbXMYAyABKA1SCXRpbWVvdXRNcxIkCg1pbnRlcnJ1cHRpYmxlGAQgASgIUg1pbnRlcnJ1'
        'cHRpYmxlEiMKBGFyZ3MYBSADKAsyDy5vZm8udjEuQXJnU3BlY1IEYXJncxIvChN1dHRlcmFuY2'
        'VfdGVtcGxhdGVzGAYgAygJUhJ1dHRlcmFuY2VUZW1wbGF0ZXM=');

@$core.Deprecated('Use argSpecDescriptor instead')
const ArgSpec$json = {
  '1': 'ArgSpec',
  '2': [
    {'1': 'name', '3': 1, '4': 1, '5': 9, '10': 'name'},
    {'1': 'type', '3': 2, '4': 1, '5': 14, '6': '.ofo.v1.ArgType', '10': 'type'},
    {'1': 'required', '3': 3, '4': 1, '5': 8, '10': 'required'},
    {'1': 'min', '3': 4, '4': 1, '5': 18, '9': 0, '10': 'min', '17': true},
    {'1': 'max', '3': 5, '4': 1, '5': 18, '9': 1, '10': 'max', '17': true},
    {'1': 'max_length', '3': 6, '4': 1, '5': 13, '9': 2, '10': 'maxLength', '17': true},
    {'1': 'choices', '3': 7, '4': 3, '5': 11, '6': '.ofo.v1.Choice', '10': 'choices'},
  ],
  '8': [
    {'1': '_min'},
    {'1': '_max'},
    {'1': '_max_length'},
  ],
};

/// Descriptor for `ArgSpec`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List argSpecDescriptor = $convert
    .base64Decode('CgdBcmdTcGVjEhIKBG5hbWUYASABKAlSBG5hbWUSIwoEdHlwZRgCIAEoDjIPLm9mby52MS5Bcm'
        'dUeXBlUgR0eXBlEhoKCHJlcXVpcmVkGAMgASgIUghyZXF1aXJlZBIVCgNtaW4YBCABKBJIAFID'
        'bWluiAEBEhUKA21heBgFIAEoEkgBUgNtYXiIAQESIgoKbWF4X2xlbmd0aBgGIAEoDUgCUgltYX'
        'hMZW5ndGiIAQESKAoHY2hvaWNlcxgHIAMoCzIOLm9mby52MS5DaG9pY2VSB2Nob2ljZXNCBgoE'
        'X21pbkIGCgRfbWF4Qg0KC19tYXhfbGVuZ3Ro');

@$core.Deprecated('Use choiceDescriptor instead')
const Choice$json = {
  '1': 'Choice',
  '2': [
    {'1': 'id', '3': 1, '4': 1, '5': 9, '10': 'id'},
    {'1': 'label', '3': 2, '4': 1, '5': 9, '10': 'label'},
  ],
};

/// Descriptor for `Choice`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List choiceDescriptor =
    $convert.base64Decode('CgZDaG9pY2USDgoCaWQYASABKAlSAmlkEhQKBWxhYmVsGAIgASgJUgVsYWJlbA==');

@$core.Deprecated('Use argDescriptor instead')
const Arg$json = {
  '1': 'Arg',
  '2': [
    {'1': 'name', '3': 1, '4': 1, '5': 9, '10': 'name'},
    {'1': 'string_value', '3': 2, '4': 1, '5': 9, '9': 0, '10': 'stringValue'},
    {'1': 'int_value', '3': 3, '4': 1, '5': 18, '9': 0, '10': 'intValue'},
    {'1': 'bool_value', '3': 4, '4': 1, '5': 8, '9': 0, '10': 'boolValue'},
    {'1': 'bytes_value', '3': 5, '4': 1, '5': 12, '9': 0, '10': 'bytesValue'},
  ],
  '8': [
    {'1': 'value'},
  ],
};

/// Descriptor for `Arg`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List argDescriptor = $convert
    .base64Decode('CgNBcmcSEgoEbmFtZRgBIAEoCVIEbmFtZRIjCgxzdHJpbmdfdmFsdWUYAiABKAlIAFILc3RyaW'
        '5nVmFsdWUSHQoJaW50X3ZhbHVlGAMgASgSSABSCGludFZhbHVlEh8KCmJvb2xfdmFsdWUYBCAB'
        'KAhIAFIJYm9vbFZhbHVlEiEKC2J5dGVzX3ZhbHVlGAUgASgMSABSCmJ5dGVzVmFsdWVCBwoFdm'
        'FsdWU=');

@$core.Deprecated('Use requestMetaDescriptor instead')
const RequestMeta$json = {
  '1': 'RequestMeta',
  '2': [
    {'1': 'id', '3': 1, '4': 1, '5': 12, '10': 'id'},
    {'1': 'protocol_version', '3': 2, '4': 1, '5': 13, '10': 'protocolVersion'},
    {'1': 'target_node', '3': 3, '4': 1, '5': 12, '10': 'targetNode'},
    {'1': 'freshness_token', '3': 4, '4': 1, '5': 12, '10': 'freshnessToken'},
    {'1': 'user_id', '3': 5, '4': 1, '5': 9, '10': 'userId'},
    {'1': 'auth_method', '3': 6, '4': 1, '5': 14, '6': '.ofo.v1.AuthMethod', '10': 'authMethod'},
    {'1': 'origin', '3': 7, '4': 1, '5': 14, '6': '.ofo.v1.Origin', '10': 'origin'},
    {'1': 'issued_at_unix_ms', '3': 8, '4': 1, '5': 4, '10': 'issuedAtUnixMs'},
    {'1': 'dry_run', '3': 9, '4': 1, '5': 8, '10': 'dryRun'},
  ],
};

/// Descriptor for `RequestMeta`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List requestMetaDescriptor = $convert
    .base64Decode('CgtSZXF1ZXN0TWV0YRIOCgJpZBgBIAEoDFICaWQSKQoQcHJvdG9jb2xfdmVyc2lvbhgCIAEoDV'
        'IPcHJvdG9jb2xWZXJzaW9uEh8KC3RhcmdldF9ub2RlGAMgASgMUgp0YXJnZXROb2RlEicKD2Zy'
        'ZXNobmVzc190b2tlbhgEIAEoDFIOZnJlc2huZXNzVG9rZW4SFwoHdXNlcl9pZBgFIAEoCVIGdX'
        'NlcklkEjMKC2F1dGhfbWV0aG9kGAYgASgOMhIub2ZvLnYxLkF1dGhNZXRob2RSCmF1dGhNZXRo'
        'b2QSJgoGb3JpZ2luGAcgASgOMg4ub2ZvLnYxLk9yaWdpblIGb3JpZ2luEikKEWlzc3VlZF9hdF'
        '91bml4X21zGAggASgEUg5pc3N1ZWRBdFVuaXhNcxIXCgdkcnlfcnVuGAkgASgIUgZkcnlSdW4=');

@$core.Deprecated('Use commandDescriptor instead')
const Command$json = {
  '1': 'Command',
  '2': [
    {'1': 'meta', '3': 1, '4': 1, '5': 11, '6': '.ofo.v1.RequestMeta', '10': 'meta'},
    {'1': 'batch_id', '3': 2, '4': 1, '5': 12, '9': 0, '10': 'batchId', '17': true},
    {'1': 'capability', '3': 3, '4': 1, '5': 9, '10': 'capability'},
    {'1': 'args', '3': 4, '4': 3, '5': 11, '6': '.ofo.v1.Arg', '10': 'args'},
  ],
  '8': [
    {'1': '_batch_id'},
  ],
};

/// Descriptor for `Command`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List commandDescriptor = $convert
    .base64Decode('CgdDb21tYW5kEicKBG1ldGEYASABKAsyEy5vZm8udjEuUmVxdWVzdE1ldGFSBG1ldGESHgoIYm'
        'F0Y2hfaWQYAiABKAxIAFIHYmF0Y2hJZIgBARIeCgpjYXBhYmlsaXR5GAMgASgJUgpjYXBhYmls'
        'aXR5Eh8KBGFyZ3MYBCADKAsyCy5vZm8udjEuQXJnUgRhcmdzQgsKCV9iYXRjaF9pZA==');

@$core.Deprecated('Use stepDescriptor instead')
const Step$json = {
  '1': 'Step',
  '2': [
    {'1': 'capability', '3': 1, '4': 1, '5': 9, '10': 'capability'},
    {'1': 'args', '3': 2, '4': 3, '5': 11, '6': '.ofo.v1.Arg', '10': 'args'},
  ],
};

/// Descriptor for `Step`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List stepDescriptor = $convert
    .base64Decode('CgRTdGVwEh4KCmNhcGFiaWxpdHkYASABKAlSCmNhcGFiaWxpdHkSHwoEYXJncxgCIAMoCzILLm'
        '9mby52MS5BcmdSBGFyZ3M=');

@$core.Deprecated('Use planDescriptor instead')
const Plan$json = {
  '1': 'Plan',
  '2': [
    {'1': 'meta', '3': 1, '4': 1, '5': 11, '6': '.ofo.v1.RequestMeta', '10': 'meta'},
    {'1': 'steps', '3': 2, '4': 3, '5': 11, '6': '.ofo.v1.Step', '10': 'steps'},
  ],
};

/// Descriptor for `Plan`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List planDescriptor = $convert
    .base64Decode('CgRQbGFuEicKBG1ldGEYASABKAsyEy5vZm8udjEuUmVxdWVzdE1ldGFSBG1ldGESIgoFc3RlcH'
        'MYAiADKAsyDC5vZm8udjEuU3RlcFIFc3RlcHM=');

@$core.Deprecated('Use confirmationRequestDescriptor instead')
const ConfirmationRequest$json = {
  '1': 'ConfirmationRequest',
  '2': [
    {'1': 'challenge_id', '3': 1, '4': 1, '5': 12, '10': 'challengeId'},
    {'1': 'request_id', '3': 2, '4': 1, '5': 12, '10': 'requestId'},
    {'1': 'kind', '3': 3, '4': 1, '5': 14, '6': '.ofo.v1.ChallengeKind', '10': 'kind'},
    {'1': 'steps', '3': 4, '4': 3, '5': 11, '6': '.ofo.v1.Step', '10': 'steps'},
    {'1': 'ttl_ms', '3': 5, '4': 1, '5': 13, '10': 'ttlMs'},
  ],
};

/// Descriptor for `ConfirmationRequest`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List confirmationRequestDescriptor = $convert
    .base64Decode('ChNDb25maXJtYXRpb25SZXF1ZXN0EiEKDGNoYWxsZW5nZV9pZBgBIAEoDFILY2hhbGxlbmdlSW'
        'QSHQoKcmVxdWVzdF9pZBgCIAEoDFIJcmVxdWVzdElkEikKBGtpbmQYAyABKA4yFS5vZm8udjEu'
        'Q2hhbGxlbmdlS2luZFIEa2luZBIiCgVzdGVwcxgEIAMoCzIMLm9mby52MS5TdGVwUgVzdGVwcx'
        'IVCgZ0dGxfbXMYBSABKA1SBXR0bE1z');

@$core.Deprecated('Use confirmationReplyDescriptor instead')
const ConfirmationReply$json = {
  '1': 'ConfirmationReply',
  '2': [
    {'1': 'challenge_id', '3': 1, '4': 1, '5': 12, '10': 'challengeId'},
    {'1': 'approved', '3': 2, '4': 1, '5': 8, '10': 'approved'},
    {'1': 'otp', '3': 3, '4': 1, '5': 9, '9': 0, '10': 'otp', '17': true},
  ],
  '8': [
    {'1': '_otp'},
  ],
};

/// Descriptor for `ConfirmationReply`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List confirmationReplyDescriptor = $convert
    .base64Decode('ChFDb25maXJtYXRpb25SZXBseRIhCgxjaGFsbGVuZ2VfaWQYASABKAxSC2NoYWxsZW5nZUlkEh'
        'oKCGFwcHJvdmVkGAIgASgIUghhcHByb3ZlZBIVCgNvdHAYAyABKAlIAFIDb3RwiAEBQgYKBF9v'
        'dHA=');

@$core.Deprecated('Use progressDescriptor instead')
const Progress$json = {
  '1': 'Progress',
  '2': [
    {'1': 'request_id', '3': 1, '4': 1, '5': 12, '10': 'requestId'},
    {'1': 'state', '3': 2, '4': 1, '5': 14, '6': '.ofo.v1.ProgressState', '10': 'state'},
    {'1': 'step_index', '3': 3, '4': 1, '5': 13, '10': 'stepIndex'},
  ],
};

/// Descriptor for `Progress`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List progressDescriptor = $convert
    .base64Decode('CghQcm9ncmVzcxIdCgpyZXF1ZXN0X2lkGAEgASgMUglyZXF1ZXN0SWQSKwoFc3RhdGUYAiABKA'
        '4yFS5vZm8udjEuUHJvZ3Jlc3NTdGF0ZVIFc3RhdGUSHQoKc3RlcF9pbmRleBgDIAEoDVIJc3Rl'
        'cEluZGV4');

@$core.Deprecated('Use fileEntryDescriptor instead')
const FileEntry$json = {
  '1': 'FileEntry',
  '2': [
    {'1': 'file_ref', '3': 1, '4': 1, '5': 12, '10': 'fileRef'},
    {'1': 'name', '3': 2, '4': 1, '5': 9, '10': 'name'},
    {'1': 'size', '3': 3, '4': 1, '5': 4, '10': 'size'},
    {'1': 'modified_unix_ms', '3': 4, '4': 1, '5': 18, '10': 'modifiedUnixMs'},
  ],
};

/// Descriptor for `FileEntry`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List fileEntryDescriptor = $convert
    .base64Decode('CglGaWxlRW50cnkSGQoIZmlsZV9yZWYYASABKAxSB2ZpbGVSZWYSEgoEbmFtZRgCIAEoCVIEbm'
        'FtZRISCgRzaXplGAMgASgEUgRzaXplEigKEG1vZGlmaWVkX3VuaXhfbXMYBCABKBJSDm1vZGlm'
        'aWVkVW5peE1z');

@$core.Deprecated('Use resultDescriptor instead')
const Result$json = {
  '1': 'Result',
  '2': [
    {'1': 'request_id', '3': 1, '4': 1, '5': 12, '10': 'requestId'},
    {'1': 'status', '3': 2, '4': 1, '5': 14, '6': '.ofo.v1.Status', '10': 'status'},
    {'1': 'values', '3': 3, '4': 3, '5': 11, '6': '.ofo.v1.Arg', '10': 'values'},
    {'1': 'files', '3': 4, '4': 3, '5': 11, '6': '.ofo.v1.FileEntry', '10': 'files'},
    {'1': 'items', '3': 5, '4': 3, '5': 11, '6': '.ofo.v1.Choice', '10': 'items'},
    {'1': 'pending_request_ids', '3': 6, '4': 3, '5': 12, '10': 'pendingRequestIds'},
  ],
};

/// Descriptor for `Result`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List resultDescriptor = $convert
    .base64Decode('CgZSZXN1bHQSHQoKcmVxdWVzdF9pZBgBIAEoDFIJcmVxdWVzdElkEiYKBnN0YXR1cxgCIAEoDj'
        'IOLm9mby52MS5TdGF0dXNSBnN0YXR1cxIjCgZ2YWx1ZXMYAyADKAsyCy5vZm8udjEuQXJnUgZ2'
        'YWx1ZXMSJwoFZmlsZXMYBCADKAsyES5vZm8udjEuRmlsZUVudHJ5UgVmaWxlcxIkCgVpdGVtcx'
        'gFIAMoCzIOLm9mby52MS5DaG9pY2VSBWl0ZW1zEi4KE3BlbmRpbmdfcmVxdWVzdF9pZHMYBiAD'
        'KAxSEXBlbmRpbmdSZXF1ZXN0SWRz');

@$core.Deprecated('Use errorDescriptor instead')
const Error$json = {
  '1': 'Error',
  '2': [
    {'1': 'request_id', '3': 1, '4': 1, '5': 12, '10': 'requestId'},
    {'1': 'code', '3': 2, '4': 1, '5': 14, '6': '.ofo.v1.ErrorCode', '10': 'code'},
    {'1': 'message', '3': 3, '4': 1, '5': 9, '10': 'message'},
  ],
};

/// Descriptor for `Error`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List errorDescriptor = $convert
    .base64Decode('CgVFcnJvchIdCgpyZXF1ZXN0X2lkGAEgASgMUglyZXF1ZXN0SWQSJQoEY29kZRgCIAEoDjIRLm'
        '9mby52MS5FcnJvckNvZGVSBGNvZGUSGAoHbWVzc2FnZRgDIAEoCVIHbWVzc2FnZQ==');

@$core.Deprecated('Use cancelDescriptor instead')
const Cancel$json = {
  '1': 'Cancel',
  '2': [
    {'1': 'request_id', '3': 1, '4': 1, '5': 12, '9': 0, '10': 'requestId'},
    {'1': 'batch_id', '3': 2, '4': 1, '5': 12, '9': 0, '10': 'batchId'},
  ],
  '8': [
    {'1': 'what'},
  ],
};

/// Descriptor for `Cancel`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List cancelDescriptor = $convert
    .base64Decode('CgZDYW5jZWwSHwoKcmVxdWVzdF9pZBgBIAEoDEgAUglyZXF1ZXN0SWQSGwoIYmF0Y2hfaWQYAi'
        'ABKAxIAFIHYmF0Y2hJZEIGCgR3aGF0');

@$core.Deprecated('Use eventDescriptor instead')
const Event$json = {
  '1': 'Event',
  '2': [
    {'1': 'name', '3': 1, '4': 1, '5': 9, '10': 'name'},
    {'1': 'values', '3': 2, '4': 3, '5': 11, '6': '.ofo.v1.Arg', '10': 'values'},
  ],
};

/// Descriptor for `Event`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List eventDescriptor = $convert
    .base64Decode('CgVFdmVudBISCgRuYW1lGAEgASgJUgRuYW1lEiMKBnZhbHVlcxgCIAMoCzILLm9mby52MS5Bcm'
        'dSBnZhbHVlcw==');

@$core.Deprecated('Use tokenRefreshDescriptor instead')
const TokenRefresh$json = {
  '1': 'TokenRefresh',
};

/// Descriptor for `TokenRefresh`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List tokenRefreshDescriptor = $convert.base64Decode('CgxUb2tlblJlZnJlc2g=');

@$core.Deprecated('Use pingDescriptor instead')
const Ping$json = {
  '1': 'Ping',
};

/// Descriptor for `Ping`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List pingDescriptor = $convert.base64Decode('CgRQaW5n');

@$core.Deprecated('Use pongDescriptor instead')
const Pong$json = {
  '1': 'Pong',
};

/// Descriptor for `Pong`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List pongDescriptor = $convert.base64Decode('CgRQb25n');

@$core.Deprecated('Use sasCommitDescriptor instead')
const SasCommit$json = {
  '1': 'SasCommit',
  '2': [
    {'1': 'commit', '3': 1, '4': 1, '5': 12, '10': 'commit'},
  ],
};

/// Descriptor for `SasCommit`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List sasCommitDescriptor =
    $convert.base64Decode('CglTYXNDb21taXQSFgoGY29tbWl0GAEgASgMUgZjb21taXQ=');

@$core.Deprecated('Use sasRevealTargetDescriptor instead')
const SasRevealTarget$json = {
  '1': 'SasRevealTarget',
  '2': [
    {'1': 'nonce', '3': 1, '4': 1, '5': 12, '10': 'nonce'},
  ],
};

/// Descriptor for `SasRevealTarget`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List sasRevealTargetDescriptor =
    $convert.base64Decode('Cg9TYXNSZXZlYWxUYXJnZXQSFAoFbm9uY2UYASABKAxSBW5vbmNl');

@$core.Deprecated('Use sasRevealControllerDescriptor instead')
const SasRevealController$json = {
  '1': 'SasRevealController',
  '2': [
    {'1': 'nonce', '3': 1, '4': 1, '5': 12, '10': 'nonce'},
  ],
};

/// Descriptor for `SasRevealController`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List sasRevealControllerDescriptor =
    $convert.base64Decode('ChNTYXNSZXZlYWxDb250cm9sbGVyEhQKBW5vbmNlGAEgASgMUgVub25jZQ==');

@$core.Deprecated('Use pairingConfirmDescriptor instead')
const PairingConfirm$json = {
  '1': 'PairingConfirm',
  '2': [
    {'1': 'accepted', '3': 1, '4': 1, '5': 8, '10': 'accepted'},
    {'1': 'version', '3': 2, '4': 1, '5': 9, '10': 'version'},
    {'1': 'platform', '3': 3, '4': 1, '5': 9, '10': 'platform'},
  ],
};

/// Descriptor for `PairingConfirm`. Decode as a `google.protobuf.DescriptorProto`.
final $typed_data.Uint8List pairingConfirmDescriptor = $convert
    .base64Decode('Cg5QYWlyaW5nQ29uZmlybRIaCghhY2NlcHRlZBgBIAEoCFIIYWNjZXB0ZWQSGAoHdmVyc2lvbh'
        'gCIAEoCVIHdmVyc2lvbhIaCghwbGF0Zm9ybRgDIAEoCVIIcGxhdGZvcm0=');
