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

import 'package:fixnum/fixnum.dart' as $fixnum;
import 'package:protobuf/protobuf.dart' as $pb;

import 'ofo.pbenum.dart';

export 'package:protobuf/protobuf.dart' show GeneratedMessageGenericExtensions;

export 'ofo.pbenum.dart';

enum Frame_Body {
  hello,
  capabilityListRequest,
  capabilityList,
  command,
  plan,
  confirmationRequest,
  confirmationReply,
  progress,
  result,
  error,
  cancel,
  event,
  tokenRefresh,
  ping,
  pong,
  policyQueryRequest,
  policyQueryResponse,
  sasCommit,
  sasRevealTarget,
  sasRevealController,
  pairingConfirm,
  notSet
}

/// One Frame per Noise transport message.
class Frame extends $pb.GeneratedMessage {
  factory Frame({
    $core.List<$core.int>? freshnessToken,
    Hello? hello,
    CapabilityListRequest? capabilityListRequest,
    CapabilityList? capabilityList,
    Command? command,
    Plan? plan,
    ConfirmationRequest? confirmationRequest,
    ConfirmationReply? confirmationReply,
    Progress? progress,
    Result? result,
    Error? error,
    Cancel? cancel,
    Event? event,
    TokenRefresh? tokenRefresh,
    Ping? ping,
    Pong? pong,
    PolicyQueryRequest? policyQueryRequest,
    PolicyQueryResponse? policyQueryResponse,
    SasCommit? sasCommit,
    SasRevealTarget? sasRevealTarget,
    SasRevealController? sasRevealController,
    PairingConfirm? pairingConfirm,
  }) {
    final result$ = Frame._();
    if (freshnessToken != null) result$.freshnessToken = freshnessToken;
    if (hello != null) result$.hello = hello;
    if (capabilityListRequest != null) result$.capabilityListRequest = capabilityListRequest;
    if (capabilityList != null) result$.capabilityList = capabilityList;
    if (command != null) result$.command = command;
    if (plan != null) result$.plan = plan;
    if (confirmationRequest != null) result$.confirmationRequest = confirmationRequest;
    if (confirmationReply != null) result$.confirmationReply = confirmationReply;
    if (progress != null) result$.progress = progress;
    if (result != null) result$.result = result;
    if (error != null) result$.error = error;
    if (cancel != null) result$.cancel = cancel;
    if (event != null) result$.event = event;
    if (tokenRefresh != null) result$.tokenRefresh = tokenRefresh;
    if (ping != null) result$.ping = ping;
    if (pong != null) result$.pong = pong;
    if (policyQueryRequest != null) result$.policyQueryRequest = policyQueryRequest;
    if (policyQueryResponse != null) result$.policyQueryResponse = policyQueryResponse;
    if (sasCommit != null) result$.sasCommit = sasCommit;
    if (sasRevealTarget != null) result$.sasRevealTarget = sasRevealTarget;
    if (sasRevealController != null) result$.sasRevealController = sasRevealController;
    if (pairingConfirm != null) result$.pairingConfirm = pairingConfirm;
    return result$;
  }

  Frame._();

  factory Frame.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Frame()..mergeFromBuffer(data, registry);
  factory Frame.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Frame()..mergeFromJson(json, registry);

  static const $core.Map<$core.int, Frame_Body> _Frame_BodyByTag = {
    10: Frame_Body.hello,
    11: Frame_Body.capabilityListRequest,
    12: Frame_Body.capabilityList,
    13: Frame_Body.command,
    14: Frame_Body.plan,
    15: Frame_Body.confirmationRequest,
    16: Frame_Body.confirmationReply,
    17: Frame_Body.progress,
    18: Frame_Body.result,
    19: Frame_Body.error,
    20: Frame_Body.cancel,
    21: Frame_Body.event,
    22: Frame_Body.tokenRefresh,
    23: Frame_Body.ping,
    24: Frame_Body.pong,
    25: Frame_Body.policyQueryRequest,
    26: Frame_Body.policyQueryResponse,
    30: Frame_Body.sasCommit,
    31: Frame_Body.sasRevealTarget,
    32: Frame_Body.sasRevealController,
    33: Frame_Body.pairingConfirm,
    0: Frame_Body.notSet
  };
  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'Frame',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: Frame.$_createMessage)
    ..oo(0, [10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 30, 31, 32, 33])
    ..a<$core.List<$core.int>>(1, _omitFieldNames ? '' : 'freshnessToken', $pb.PbFieldType.OY)
    ..aOM<Hello>(10, _omitFieldNames ? '' : 'hello', subBuilder: Hello.$_createMessage)
    ..aOM<CapabilityListRequest>(11, _omitFieldNames ? '' : 'capabilityListRequest',
        subBuilder: CapabilityListRequest.$_createMessage)
    ..aOM<CapabilityList>(12, _omitFieldNames ? '' : 'capabilityList',
        subBuilder: CapabilityList.$_createMessage)
    ..aOM<Command>(13, _omitFieldNames ? '' : 'command', subBuilder: Command.$_createMessage)
    ..aOM<Plan>(14, _omitFieldNames ? '' : 'plan', subBuilder: Plan.$_createMessage)
    ..aOM<ConfirmationRequest>(15, _omitFieldNames ? '' : 'confirmationRequest',
        subBuilder: ConfirmationRequest.$_createMessage)
    ..aOM<ConfirmationReply>(16, _omitFieldNames ? '' : 'confirmationReply',
        subBuilder: ConfirmationReply.$_createMessage)
    ..aOM<Progress>(17, _omitFieldNames ? '' : 'progress', subBuilder: Progress.$_createMessage)
    ..aOM<Result>(18, _omitFieldNames ? '' : 'result', subBuilder: Result.$_createMessage)
    ..aOM<Error>(19, _omitFieldNames ? '' : 'error', subBuilder: Error.$_createMessage)
    ..aOM<Cancel>(20, _omitFieldNames ? '' : 'cancel', subBuilder: Cancel.$_createMessage)
    ..aOM<Event>(21, _omitFieldNames ? '' : 'event', subBuilder: Event.$_createMessage)
    ..aOM<TokenRefresh>(22, _omitFieldNames ? '' : 'tokenRefresh',
        subBuilder: TokenRefresh.$_createMessage)
    ..aOM<Ping>(23, _omitFieldNames ? '' : 'ping', subBuilder: Ping.$_createMessage)
    ..aOM<Pong>(24, _omitFieldNames ? '' : 'pong', subBuilder: Pong.$_createMessage)
    ..aOM<PolicyQueryRequest>(25, _omitFieldNames ? '' : 'policyQueryRequest',
        subBuilder: PolicyQueryRequest.$_createMessage)
    ..aOM<PolicyQueryResponse>(26, _omitFieldNames ? '' : 'policyQueryResponse',
        subBuilder: PolicyQueryResponse.$_createMessage)
    ..aOM<SasCommit>(30, _omitFieldNames ? '' : 'sasCommit', subBuilder: SasCommit.$_createMessage)
    ..aOM<SasRevealTarget>(31, _omitFieldNames ? '' : 'sasRevealTarget',
        subBuilder: SasRevealTarget.$_createMessage)
    ..aOM<SasRevealController>(32, _omitFieldNames ? '' : 'sasRevealController',
        subBuilder: SasRevealController.$_createMessage)
    ..aOM<PairingConfirm>(33, _omitFieldNames ? '' : 'pairingConfirm',
        subBuilder: PairingConfirm.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Frame clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Frame copyWith(void Function(Frame) updates) =>
      super.copyWith((message) => updates(message as Frame)) as Frame;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use Frame() / Frame.new instead')
  static Frame create() => Frame._();
  static $pb.GeneratedMessage $_createMessage() => Frame._();
  @$core.override
  Frame createEmptyInstance() => Frame._();
  @$core.pragma('dart2js:noInline')
  static Frame getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<Frame>(Frame.$_createMessage);
  static Frame? _defaultInstance;

  @$pb.TagNumber(10)
  @$pb.TagNumber(11)
  @$pb.TagNumber(12)
  @$pb.TagNumber(13)
  @$pb.TagNumber(14)
  @$pb.TagNumber(15)
  @$pb.TagNumber(16)
  @$pb.TagNumber(17)
  @$pb.TagNumber(18)
  @$pb.TagNumber(19)
  @$pb.TagNumber(20)
  @$pb.TagNumber(21)
  @$pb.TagNumber(22)
  @$pb.TagNumber(23)
  @$pb.TagNumber(24)
  @$pb.TagNumber(25)
  @$pb.TagNumber(26)
  @$pb.TagNumber(30)
  @$pb.TagNumber(31)
  @$pb.TagNumber(32)
  @$pb.TagNumber(33)
  Frame_Body whichBody() => _Frame_BodyByTag[$_whichOneof(0)]!;
  @$pb.TagNumber(10)
  @$pb.TagNumber(11)
  @$pb.TagNumber(12)
  @$pb.TagNumber(13)
  @$pb.TagNumber(14)
  @$pb.TagNumber(15)
  @$pb.TagNumber(16)
  @$pb.TagNumber(17)
  @$pb.TagNumber(18)
  @$pb.TagNumber(19)
  @$pb.TagNumber(20)
  @$pb.TagNumber(21)
  @$pb.TagNumber(22)
  @$pb.TagNumber(23)
  @$pb.TagNumber(24)
  @$pb.TagNumber(25)
  @$pb.TagNumber(26)
  @$pb.TagNumber(30)
  @$pb.TagNumber(31)
  @$pb.TagNumber(32)
  @$pb.TagNumber(33)
  void clearBody() => $_clearField($_whichOneof(0));

  /// Target -> Controller only. Any Target frame may carry a new token (16 bytes).
  @$pb.TagNumber(1)
  $core.List<$core.int> get freshnessToken => $_getN(0);
  @$pb.TagNumber(1)
  set freshnessToken($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasFreshnessToken() => $_has(0);
  @$pb.TagNumber(1)
  void clearFreshnessToken() => $_clearField(1);

  @$pb.TagNumber(10)
  Hello get hello => $_getN(1);
  @$pb.TagNumber(10)
  set hello(Hello value) => $_setField(10, value);
  @$pb.TagNumber(10)
  $core.bool hasHello() => $_has(1);
  @$pb.TagNumber(10)
  void clearHello() => $_clearField(10);
  @$pb.TagNumber(10)
  Hello ensureHello() => $_ensure(1);

  @$pb.TagNumber(11)
  CapabilityListRequest get capabilityListRequest => $_getN(2);
  @$pb.TagNumber(11)
  set capabilityListRequest(CapabilityListRequest value) => $_setField(11, value);
  @$pb.TagNumber(11)
  $core.bool hasCapabilityListRequest() => $_has(2);
  @$pb.TagNumber(11)
  void clearCapabilityListRequest() => $_clearField(11);
  @$pb.TagNumber(11)
  CapabilityListRequest ensureCapabilityListRequest() => $_ensure(2);

  @$pb.TagNumber(12)
  CapabilityList get capabilityList => $_getN(3);
  @$pb.TagNumber(12)
  set capabilityList(CapabilityList value) => $_setField(12, value);
  @$pb.TagNumber(12)
  $core.bool hasCapabilityList() => $_has(3);
  @$pb.TagNumber(12)
  void clearCapabilityList() => $_clearField(12);
  @$pb.TagNumber(12)
  CapabilityList ensureCapabilityList() => $_ensure(3);

  @$pb.TagNumber(13)
  Command get command => $_getN(4);
  @$pb.TagNumber(13)
  set command(Command value) => $_setField(13, value);
  @$pb.TagNumber(13)
  $core.bool hasCommand() => $_has(4);
  @$pb.TagNumber(13)
  void clearCommand() => $_clearField(13);
  @$pb.TagNumber(13)
  Command ensureCommand() => $_ensure(4);

  @$pb.TagNumber(14)
  Plan get plan => $_getN(5);
  @$pb.TagNumber(14)
  set plan(Plan value) => $_setField(14, value);
  @$pb.TagNumber(14)
  $core.bool hasPlan() => $_has(5);
  @$pb.TagNumber(14)
  void clearPlan() => $_clearField(14);
  @$pb.TagNumber(14)
  Plan ensurePlan() => $_ensure(5);

  @$pb.TagNumber(15)
  ConfirmationRequest get confirmationRequest => $_getN(6);
  @$pb.TagNumber(15)
  set confirmationRequest(ConfirmationRequest value) => $_setField(15, value);
  @$pb.TagNumber(15)
  $core.bool hasConfirmationRequest() => $_has(6);
  @$pb.TagNumber(15)
  void clearConfirmationRequest() => $_clearField(15);
  @$pb.TagNumber(15)
  ConfirmationRequest ensureConfirmationRequest() => $_ensure(6);

  @$pb.TagNumber(16)
  ConfirmationReply get confirmationReply => $_getN(7);
  @$pb.TagNumber(16)
  set confirmationReply(ConfirmationReply value) => $_setField(16, value);
  @$pb.TagNumber(16)
  $core.bool hasConfirmationReply() => $_has(7);
  @$pb.TagNumber(16)
  void clearConfirmationReply() => $_clearField(16);
  @$pb.TagNumber(16)
  ConfirmationReply ensureConfirmationReply() => $_ensure(7);

  @$pb.TagNumber(17)
  Progress get progress => $_getN(8);
  @$pb.TagNumber(17)
  set progress(Progress value) => $_setField(17, value);
  @$pb.TagNumber(17)
  $core.bool hasProgress() => $_has(8);
  @$pb.TagNumber(17)
  void clearProgress() => $_clearField(17);
  @$pb.TagNumber(17)
  Progress ensureProgress() => $_ensure(8);

  @$pb.TagNumber(18)
  Result get result => $_getN(9);
  @$pb.TagNumber(18)
  set result(Result value) => $_setField(18, value);
  @$pb.TagNumber(18)
  $core.bool hasResult() => $_has(9);
  @$pb.TagNumber(18)
  void clearResult() => $_clearField(18);
  @$pb.TagNumber(18)
  Result ensureResult() => $_ensure(9);

  @$pb.TagNumber(19)
  Error get error => $_getN(10);
  @$pb.TagNumber(19)
  set error(Error value) => $_setField(19, value);
  @$pb.TagNumber(19)
  $core.bool hasError() => $_has(10);
  @$pb.TagNumber(19)
  void clearError() => $_clearField(19);
  @$pb.TagNumber(19)
  Error ensureError() => $_ensure(10);

  @$pb.TagNumber(20)
  Cancel get cancel => $_getN(11);
  @$pb.TagNumber(20)
  set cancel(Cancel value) => $_setField(20, value);
  @$pb.TagNumber(20)
  $core.bool hasCancel() => $_has(11);
  @$pb.TagNumber(20)
  void clearCancel() => $_clearField(20);
  @$pb.TagNumber(20)
  Cancel ensureCancel() => $_ensure(11);

  @$pb.TagNumber(21)
  Event get event => $_getN(12);
  @$pb.TagNumber(21)
  set event(Event value) => $_setField(21, value);
  @$pb.TagNumber(21)
  $core.bool hasEvent() => $_has(12);
  @$pb.TagNumber(21)
  void clearEvent() => $_clearField(21);
  @$pb.TagNumber(21)
  Event ensureEvent() => $_ensure(12);

  @$pb.TagNumber(22)
  TokenRefresh get tokenRefresh => $_getN(13);
  @$pb.TagNumber(22)
  set tokenRefresh(TokenRefresh value) => $_setField(22, value);
  @$pb.TagNumber(22)
  $core.bool hasTokenRefresh() => $_has(13);
  @$pb.TagNumber(22)
  void clearTokenRefresh() => $_clearField(22);
  @$pb.TagNumber(22)
  TokenRefresh ensureTokenRefresh() => $_ensure(13);

  @$pb.TagNumber(23)
  Ping get ping => $_getN(14);
  @$pb.TagNumber(23)
  set ping(Ping value) => $_setField(23, value);
  @$pb.TagNumber(23)
  $core.bool hasPing() => $_has(14);
  @$pb.TagNumber(23)
  void clearPing() => $_clearField(23);
  @$pb.TagNumber(23)
  Ping ensurePing() => $_ensure(14);

  @$pb.TagNumber(24)
  Pong get pong => $_getN(15);
  @$pb.TagNumber(24)
  set pong(Pong value) => $_setField(24, value);
  @$pb.TagNumber(24)
  $core.bool hasPong() => $_has(15);
  @$pb.TagNumber(24)
  void clearPong() => $_clearField(24);
  @$pb.TagNumber(24)
  Pong ensurePong() => $_ensure(15);

  @$pb.TagNumber(25)
  PolicyQueryRequest get policyQueryRequest => $_getN(16);
  @$pb.TagNumber(25)
  set policyQueryRequest(PolicyQueryRequest value) => $_setField(25, value);
  @$pb.TagNumber(25)
  $core.bool hasPolicyQueryRequest() => $_has(16);
  @$pb.TagNumber(25)
  void clearPolicyQueryRequest() => $_clearField(25);
  @$pb.TagNumber(25)
  PolicyQueryRequest ensurePolicyQueryRequest() => $_ensure(16);

  @$pb.TagNumber(26)
  PolicyQueryResponse get policyQueryResponse => $_getN(17);
  @$pb.TagNumber(26)
  set policyQueryResponse(PolicyQueryResponse value) => $_setField(26, value);
  @$pb.TagNumber(26)
  $core.bool hasPolicyQueryResponse() => $_has(17);
  @$pb.TagNumber(26)
  void clearPolicyQueryResponse() => $_clearField(26);
  @$pb.TagNumber(26)
  PolicyQueryResponse ensurePolicyQueryResponse() => $_ensure(17);

  @$pb.TagNumber(30)
  SasCommit get sasCommit => $_getN(18);
  @$pb.TagNumber(30)
  set sasCommit(SasCommit value) => $_setField(30, value);
  @$pb.TagNumber(30)
  $core.bool hasSasCommit() => $_has(18);
  @$pb.TagNumber(30)
  void clearSasCommit() => $_clearField(30);
  @$pb.TagNumber(30)
  SasCommit ensureSasCommit() => $_ensure(18);

  @$pb.TagNumber(31)
  SasRevealTarget get sasRevealTarget => $_getN(19);
  @$pb.TagNumber(31)
  set sasRevealTarget(SasRevealTarget value) => $_setField(31, value);
  @$pb.TagNumber(31)
  $core.bool hasSasRevealTarget() => $_has(19);
  @$pb.TagNumber(31)
  void clearSasRevealTarget() => $_clearField(31);
  @$pb.TagNumber(31)
  SasRevealTarget ensureSasRevealTarget() => $_ensure(19);

  @$pb.TagNumber(32)
  SasRevealController get sasRevealController => $_getN(20);
  @$pb.TagNumber(32)
  set sasRevealController(SasRevealController value) => $_setField(32, value);
  @$pb.TagNumber(32)
  $core.bool hasSasRevealController() => $_has(20);
  @$pb.TagNumber(32)
  void clearSasRevealController() => $_clearField(32);
  @$pb.TagNumber(32)
  SasRevealController ensureSasRevealController() => $_ensure(20);

  @$pb.TagNumber(33)
  PairingConfirm get pairingConfirm => $_getN(21);
  @$pb.TagNumber(33)
  set pairingConfirm(PairingConfirm value) => $_setField(33, value);
  @$pb.TagNumber(33)
  $core.bool hasPairingConfirm() => $_has(21);
  @$pb.TagNumber(33)
  void clearPairingConfirm() => $_clearField(33);
  @$pb.TagNumber(33)
  PairingConfirm ensurePairingConfirm() => $_ensure(21);
}

class Hello extends $pb.GeneratedMessage {
  factory Hello({
    $core.int? protocolVersion,
    $core.List<$core.int>? manifestHash,
    $core.bool? controller,
    $core.bool? target,
  }) {
    final result = Hello._();
    if (protocolVersion != null) result.protocolVersion = protocolVersion;
    if (manifestHash != null) result.manifestHash = manifestHash;
    if (controller != null) result.controller = controller;
    if (target != null) result.target = target;
    return result;
  }

  Hello._();

  factory Hello.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Hello()..mergeFromBuffer(data, registry);
  factory Hello.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Hello()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'Hello',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: Hello.$_createMessage)
    ..aI(1, _omitFieldNames ? '' : 'protocolVersion', fieldType: $pb.PbFieldType.OU3)
    ..a<$core.List<$core.int>>(2, _omitFieldNames ? '' : 'manifestHash', $pb.PbFieldType.OY)
    ..aOB(3, _omitFieldNames ? '' : 'controller')
    ..aOB(4, _omitFieldNames ? '' : 'target')
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Hello clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Hello copyWith(void Function(Hello) updates) =>
      super.copyWith((message) => updates(message as Hello)) as Hello;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use Hello() / Hello.new instead')
  static Hello create() => Hello._();
  static $pb.GeneratedMessage $_createMessage() => Hello._();
  @$core.override
  Hello createEmptyInstance() => Hello._();
  @$core.pragma('dart2js:noInline')
  static Hello getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<Hello>(Hello.$_createMessage);
  static Hello? _defaultInstance;

  @$pb.TagNumber(1)
  $core.int get protocolVersion => $_getIZ(0);
  @$pb.TagNumber(1)
  set protocolVersion($core.int value) => $_setUnsignedInt32(0, value);
  @$pb.TagNumber(1)
  $core.bool hasProtocolVersion() => $_has(0);
  @$pb.TagNumber(1)
  void clearProtocolVersion() => $_clearField(1);

  @$pb.TagNumber(2)
  $core.List<$core.int> get manifestHash => $_getN(1);
  @$pb.TagNumber(2)
  set manifestHash($core.List<$core.int> value) => $_setBytes(1, value);
  @$pb.TagNumber(2)
  $core.bool hasManifestHash() => $_has(1);
  @$pb.TagNumber(2)
  void clearManifestHash() => $_clearField(2);

  @$pb.TagNumber(3)
  $core.bool get controller => $_getBF(2);
  @$pb.TagNumber(3)
  set controller($core.bool value) => $_setBool(2, value);
  @$pb.TagNumber(3)
  $core.bool hasController() => $_has(2);
  @$pb.TagNumber(3)
  void clearController() => $_clearField(3);

  @$pb.TagNumber(4)
  $core.bool get target => $_getBF(3);
  @$pb.TagNumber(4)
  set target($core.bool value) => $_setBool(3, value);
  @$pb.TagNumber(4)
  $core.bool hasTarget() => $_has(3);
  @$pb.TagNumber(4)
  void clearTarget() => $_clearField(4);
}

class CapabilityListRequest extends $pb.GeneratedMessage {
  factory CapabilityListRequest() => CapabilityListRequest._();

  CapabilityListRequest._();

  factory CapabilityListRequest.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      CapabilityListRequest()..mergeFromBuffer(data, registry);
  factory CapabilityListRequest.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      CapabilityListRequest()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(
      _omitMessageNames ? '' : 'CapabilityListRequest',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: CapabilityListRequest.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  CapabilityListRequest clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  CapabilityListRequest copyWith(void Function(CapabilityListRequest) updates) =>
      super.copyWith((message) => updates(message as CapabilityListRequest))
          as CapabilityListRequest;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use CapabilityListRequest() / CapabilityListRequest.new instead')
  static CapabilityListRequest create() => CapabilityListRequest._();
  static $pb.GeneratedMessage $_createMessage() => CapabilityListRequest._();
  @$core.override
  CapabilityListRequest createEmptyInstance() => CapabilityListRequest._();
  @$core.pragma('dart2js:noInline')
  static CapabilityListRequest getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<CapabilityListRequest>(
          CapabilityListRequest.$_createMessage);
  static CapabilityListRequest? _defaultInstance;
}

/// manifest_hash covers the exact serialized bytes of this message as sent.
class CapabilityList extends $pb.GeneratedMessage {
  factory CapabilityList({
    $core.Iterable<Capability>? capabilities,
  }) {
    final result = CapabilityList._();
    if (capabilities != null) result.capabilities.addAll(capabilities);
    return result;
  }

  CapabilityList._();

  factory CapabilityList.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      CapabilityList()..mergeFromBuffer(data, registry);
  factory CapabilityList.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      CapabilityList()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'CapabilityList',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: CapabilityList.$_createMessage)
    ..pPM<Capability>(1, _omitFieldNames ? '' : 'capabilities',
        subBuilder: Capability.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  CapabilityList clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  CapabilityList copyWith(void Function(CapabilityList) updates) =>
      super.copyWith((message) => updates(message as CapabilityList)) as CapabilityList;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use CapabilityList() / CapabilityList.new instead')
  static CapabilityList create() => CapabilityList._();
  static $pb.GeneratedMessage $_createMessage() => CapabilityList._();
  @$core.override
  CapabilityList createEmptyInstance() => CapabilityList._();
  @$core.pragma('dart2js:noInline')
  static CapabilityList getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<CapabilityList>(CapabilityList.$_createMessage);
  static CapabilityList? _defaultInstance;

  @$pb.TagNumber(1)
  $pb.PbList<Capability> get capabilities => $_getList(0);
}

class PolicyQueryRequest extends $pb.GeneratedMessage {
  factory PolicyQueryRequest() => PolicyQueryRequest._();

  PolicyQueryRequest._();

  factory PolicyQueryRequest.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      PolicyQueryRequest()..mergeFromBuffer(data, registry);
  factory PolicyQueryRequest.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      PolicyQueryRequest()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'PolicyQueryRequest',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: PolicyQueryRequest.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  PolicyQueryRequest clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  PolicyQueryRequest copyWith(void Function(PolicyQueryRequest) updates) =>
      super.copyWith((message) => updates(message as PolicyQueryRequest)) as PolicyQueryRequest;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use PolicyQueryRequest() / PolicyQueryRequest.new instead')
  static PolicyQueryRequest create() => PolicyQueryRequest._();
  static $pb.GeneratedMessage $_createMessage() => PolicyQueryRequest._();
  @$core.override
  PolicyQueryRequest createEmptyInstance() => PolicyQueryRequest._();
  @$core.pragma('dart2js:noInline')
  static PolicyQueryRequest getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<PolicyQueryRequest>(PolicyQueryRequest.$_createMessage);
  static PolicyQueryRequest? _defaultInstance;
}

class PolicyGrantEntry extends $pb.GeneratedMessage {
  factory PolicyGrantEntry({
    $core.String? capability,
    $core.String? grant,
  }) {
    final result = PolicyGrantEntry._();
    if (capability != null) result.capability = capability;
    if (grant != null) result.grant = grant;
    return result;
  }

  PolicyGrantEntry._();

  factory PolicyGrantEntry.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      PolicyGrantEntry()..mergeFromBuffer(data, registry);
  factory PolicyGrantEntry.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      PolicyGrantEntry()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'PolicyGrantEntry',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: PolicyGrantEntry.$_createMessage)
    ..aOS(1, _omitFieldNames ? '' : 'capability')
    ..aOS(2, _omitFieldNames ? '' : 'grant')
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  PolicyGrantEntry clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  PolicyGrantEntry copyWith(void Function(PolicyGrantEntry) updates) =>
      super.copyWith((message) => updates(message as PolicyGrantEntry)) as PolicyGrantEntry;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use PolicyGrantEntry() / PolicyGrantEntry.new instead')
  static PolicyGrantEntry create() => PolicyGrantEntry._();
  static $pb.GeneratedMessage $_createMessage() => PolicyGrantEntry._();
  @$core.override
  PolicyGrantEntry createEmptyInstance() => PolicyGrantEntry._();
  @$core.pragma('dart2js:noInline')
  static PolicyGrantEntry getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<PolicyGrantEntry>(PolicyGrantEntry.$_createMessage);
  static PolicyGrantEntry? _defaultInstance;

  @$pb.TagNumber(1)
  $core.String get capability => $_getSZ(0);
  @$pb.TagNumber(1)
  set capability($core.String value) => $_setString(0, value);
  @$pb.TagNumber(1)
  $core.bool hasCapability() => $_has(0);
  @$pb.TagNumber(1)
  void clearCapability() => $_clearField(1);

  @$pb.TagNumber(2)
  $core.String get grant => $_getSZ(1);
  @$pb.TagNumber(2)
  set grant($core.String value) => $_setString(1, value);
  @$pb.TagNumber(2)
  $core.bool hasGrant() => $_has(1);
  @$pb.TagNumber(2)
  void clearGrant() => $_clearField(2);
}

/// Target -> Controller only: returns ONLY the authenticated caller's own grants.
class PolicyQueryResponse extends $pb.GeneratedMessage {
  factory PolicyQueryResponse({
    $core.Iterable<PolicyGrantEntry>? grants,
  }) {
    final result = PolicyQueryResponse._();
    if (grants != null) result.grants.addAll(grants);
    return result;
  }

  PolicyQueryResponse._();

  factory PolicyQueryResponse.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      PolicyQueryResponse()..mergeFromBuffer(data, registry);
  factory PolicyQueryResponse.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      PolicyQueryResponse()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'PolicyQueryResponse',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: PolicyQueryResponse.$_createMessage)
    ..pPM<PolicyGrantEntry>(1, _omitFieldNames ? '' : 'grants',
        subBuilder: PolicyGrantEntry.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  PolicyQueryResponse clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  PolicyQueryResponse copyWith(void Function(PolicyQueryResponse) updates) =>
      super.copyWith((message) => updates(message as PolicyQueryResponse)) as PolicyQueryResponse;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use PolicyQueryResponse() / PolicyQueryResponse.new instead')
  static PolicyQueryResponse create() => PolicyQueryResponse._();
  static $pb.GeneratedMessage $_createMessage() => PolicyQueryResponse._();
  @$core.override
  PolicyQueryResponse createEmptyInstance() => PolicyQueryResponse._();
  @$core.pragma('dart2js:noInline')
  static PolicyQueryResponse getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<PolicyQueryResponse>(PolicyQueryResponse.$_createMessage);
  static PolicyQueryResponse? _defaultInstance;

  @$pb.TagNumber(1)
  $pb.PbList<PolicyGrantEntry> get grants => $_getList(0);
}

class Capability extends $pb.GeneratedMessage {
  factory Capability({
    $core.String? id,
    $core.int? tier,
    $core.int? timeoutMs,
    $core.bool? interruptible,
    $core.Iterable<ArgSpec>? args,
    $core.Iterable<$core.String>? utteranceTemplates,
  }) {
    final result = Capability._();
    if (id != null) result.id = id;
    if (tier != null) result.tier = tier;
    if (timeoutMs != null) result.timeoutMs = timeoutMs;
    if (interruptible != null) result.interruptible = interruptible;
    if (args != null) result.args.addAll(args);
    if (utteranceTemplates != null) result.utteranceTemplates.addAll(utteranceTemplates);
    return result;
  }

  Capability._();

  factory Capability.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Capability()..mergeFromBuffer(data, registry);
  factory Capability.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Capability()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'Capability',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: Capability.$_createMessage)
    ..aOS(1, _omitFieldNames ? '' : 'id')
    ..aI(2, _omitFieldNames ? '' : 'tier', fieldType: $pb.PbFieldType.OU3)
    ..aI(3, _omitFieldNames ? '' : 'timeoutMs', fieldType: $pb.PbFieldType.OU3)
    ..aOB(4, _omitFieldNames ? '' : 'interruptible')
    ..pPM<ArgSpec>(5, _omitFieldNames ? '' : 'args', subBuilder: ArgSpec.$_createMessage)
    ..pPS(6, _omitFieldNames ? '' : 'utteranceTemplates')
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Capability clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Capability copyWith(void Function(Capability) updates) =>
      super.copyWith((message) => updates(message as Capability)) as Capability;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use Capability() / Capability.new instead')
  static Capability create() => Capability._();
  static $pb.GeneratedMessage $_createMessage() => Capability._();
  @$core.override
  Capability createEmptyInstance() => Capability._();
  @$core.pragma('dart2js:noInline')
  static Capability getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<Capability>(Capability.$_createMessage);
  static Capability? _defaultInstance;

  @$pb.TagNumber(1)
  $core.String get id => $_getSZ(0);
  @$pb.TagNumber(1)
  set id($core.String value) => $_setString(0, value);
  @$pb.TagNumber(1)
  $core.bool hasId() => $_has(0);
  @$pb.TagNumber(1)
  void clearId() => $_clearField(1);

  @$pb.TagNumber(2)
  $core.int get tier => $_getIZ(1);
  @$pb.TagNumber(2)
  set tier($core.int value) => $_setUnsignedInt32(1, value);
  @$pb.TagNumber(2)
  $core.bool hasTier() => $_has(1);
  @$pb.TagNumber(2)
  void clearTier() => $_clearField(2);

  @$pb.TagNumber(3)
  $core.int get timeoutMs => $_getIZ(2);
  @$pb.TagNumber(3)
  set timeoutMs($core.int value) => $_setUnsignedInt32(2, value);
  @$pb.TagNumber(3)
  $core.bool hasTimeoutMs() => $_has(2);
  @$pb.TagNumber(3)
  void clearTimeoutMs() => $_clearField(3);

  @$pb.TagNumber(4)
  $core.bool get interruptible => $_getBF(3);
  @$pb.TagNumber(4)
  set interruptible($core.bool value) => $_setBool(3, value);
  @$pb.TagNumber(4)
  $core.bool hasInterruptible() => $_has(3);
  @$pb.TagNumber(4)
  void clearInterruptible() => $_clearField(4);

  @$pb.TagNumber(5)
  $pb.PbList<ArgSpec> get args => $_getList(4);

  @$pb.TagNumber(6)
  $pb.PbList<$core.String> get utteranceTemplates => $_getList(5);
}

class ArgSpec extends $pb.GeneratedMessage {
  factory ArgSpec({
    $core.String? name,
    ArgType? type,
    $core.bool? required,
    $fixnum.Int64? min,
    $fixnum.Int64? max,
    $core.int? maxLength,
    $core.Iterable<Choice>? choices,
  }) {
    final result = ArgSpec._();
    if (name != null) result.name = name;
    if (type != null) result.type = type;
    if (required != null) result.required = required;
    if (min != null) result.min = min;
    if (max != null) result.max = max;
    if (maxLength != null) result.maxLength = maxLength;
    if (choices != null) result.choices.addAll(choices);
    return result;
  }

  ArgSpec._();

  factory ArgSpec.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      ArgSpec()..mergeFromBuffer(data, registry);
  factory ArgSpec.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      ArgSpec()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'ArgSpec',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: ArgSpec.$_createMessage)
    ..aOS(1, _omitFieldNames ? '' : 'name')
    ..aE<ArgType>(2, _omitFieldNames ? '' : 'type', enumValues: ArgType.values)
    ..aOB(3, _omitFieldNames ? '' : 'required')
    ..a<$fixnum.Int64>(4, _omitFieldNames ? '' : 'min', $pb.PbFieldType.OS6,
        defaultOrMaker: $fixnum.Int64.ZERO)
    ..a<$fixnum.Int64>(5, _omitFieldNames ? '' : 'max', $pb.PbFieldType.OS6,
        defaultOrMaker: $fixnum.Int64.ZERO)
    ..aI(6, _omitFieldNames ? '' : 'maxLength', fieldType: $pb.PbFieldType.OU3)
    ..pPM<Choice>(7, _omitFieldNames ? '' : 'choices', subBuilder: Choice.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  ArgSpec clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  ArgSpec copyWith(void Function(ArgSpec) updates) =>
      super.copyWith((message) => updates(message as ArgSpec)) as ArgSpec;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use ArgSpec() / ArgSpec.new instead')
  static ArgSpec create() => ArgSpec._();
  static $pb.GeneratedMessage $_createMessage() => ArgSpec._();
  @$core.override
  ArgSpec createEmptyInstance() => ArgSpec._();
  @$core.pragma('dart2js:noInline')
  static ArgSpec getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<ArgSpec>(ArgSpec.$_createMessage);
  static ArgSpec? _defaultInstance;

  @$pb.TagNumber(1)
  $core.String get name => $_getSZ(0);
  @$pb.TagNumber(1)
  set name($core.String value) => $_setString(0, value);
  @$pb.TagNumber(1)
  $core.bool hasName() => $_has(0);
  @$pb.TagNumber(1)
  void clearName() => $_clearField(1);

  @$pb.TagNumber(2)
  ArgType get type => $_getN(1);
  @$pb.TagNumber(2)
  set type(ArgType value) => $_setField(2, value);
  @$pb.TagNumber(2)
  $core.bool hasType() => $_has(1);
  @$pb.TagNumber(2)
  void clearType() => $_clearField(2);

  @$pb.TagNumber(3)
  $core.bool get required => $_getBF(2);
  @$pb.TagNumber(3)
  set required($core.bool value) => $_setBool(2, value);
  @$pb.TagNumber(3)
  $core.bool hasRequired() => $_has(2);
  @$pb.TagNumber(3)
  void clearRequired() => $_clearField(3);

  @$pb.TagNumber(4)
  $fixnum.Int64 get min => $_getI64(3);
  @$pb.TagNumber(4)
  set min($fixnum.Int64 value) => $_setInt64(3, value);
  @$pb.TagNumber(4)
  $core.bool hasMin() => $_has(3);
  @$pb.TagNumber(4)
  void clearMin() => $_clearField(4);

  @$pb.TagNumber(5)
  $fixnum.Int64 get max => $_getI64(4);
  @$pb.TagNumber(5)
  set max($fixnum.Int64 value) => $_setInt64(4, value);
  @$pb.TagNumber(5)
  $core.bool hasMax() => $_has(4);
  @$pb.TagNumber(5)
  void clearMax() => $_clearField(5);

  @$pb.TagNumber(6)
  $core.int get maxLength => $_getIZ(5);
  @$pb.TagNumber(6)
  set maxLength($core.int value) => $_setUnsignedInt32(5, value);
  @$pb.TagNumber(6)
  $core.bool hasMaxLength() => $_has(5);
  @$pb.TagNumber(6)
  void clearMaxLength() => $_clearField(6);

  @$pb.TagNumber(7)
  $pb.PbList<Choice> get choices => $_getList(6);
}

class Choice extends $pb.GeneratedMessage {
  factory Choice({
    $core.String? id,
    $core.String? label,
  }) {
    final result = Choice._();
    if (id != null) result.id = id;
    if (label != null) result.label = label;
    return result;
  }

  Choice._();

  factory Choice.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Choice()..mergeFromBuffer(data, registry);
  factory Choice.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Choice()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'Choice',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: Choice.$_createMessage)
    ..aOS(1, _omitFieldNames ? '' : 'id')
    ..aOS(2, _omitFieldNames ? '' : 'label')
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Choice clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Choice copyWith(void Function(Choice) updates) =>
      super.copyWith((message) => updates(message as Choice)) as Choice;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use Choice() / Choice.new instead')
  static Choice create() => Choice._();
  static $pb.GeneratedMessage $_createMessage() => Choice._();
  @$core.override
  Choice createEmptyInstance() => Choice._();
  @$core.pragma('dart2js:noInline')
  static Choice getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<Choice>(Choice.$_createMessage);
  static Choice? _defaultInstance;

  @$pb.TagNumber(1)
  $core.String get id => $_getSZ(0);
  @$pb.TagNumber(1)
  set id($core.String value) => $_setString(0, value);
  @$pb.TagNumber(1)
  $core.bool hasId() => $_has(0);
  @$pb.TagNumber(1)
  void clearId() => $_clearField(1);

  @$pb.TagNumber(2)
  $core.String get label => $_getSZ(1);
  @$pb.TagNumber(2)
  set label($core.String value) => $_setString(1, value);
  @$pb.TagNumber(2)
  $core.bool hasLabel() => $_has(1);
  @$pb.TagNumber(2)
  void clearLabel() => $_clearField(2);
}

enum Arg_Value { stringValue, intValue, boolValue, bytesValue, notSet }

/// Duplicate names are rejected.
class Arg extends $pb.GeneratedMessage {
  factory Arg({
    $core.String? name,
    $core.String? stringValue,
    $fixnum.Int64? intValue,
    $core.bool? boolValue,
    $core.List<$core.int>? bytesValue,
  }) {
    final result = Arg._();
    if (name != null) result.name = name;
    if (stringValue != null) result.stringValue = stringValue;
    if (intValue != null) result.intValue = intValue;
    if (boolValue != null) result.boolValue = boolValue;
    if (bytesValue != null) result.bytesValue = bytesValue;
    return result;
  }

  Arg._();

  factory Arg.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Arg()..mergeFromBuffer(data, registry);
  factory Arg.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Arg()..mergeFromJson(json, registry);

  static const $core.Map<$core.int, Arg_Value> _Arg_ValueByTag = {
    2: Arg_Value.stringValue,
    3: Arg_Value.intValue,
    4: Arg_Value.boolValue,
    5: Arg_Value.bytesValue,
    0: Arg_Value.notSet
  };
  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'Arg',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: Arg.$_createMessage)
    ..oo(0, [2, 3, 4, 5])
    ..aOS(1, _omitFieldNames ? '' : 'name')
    ..aOS(2, _omitFieldNames ? '' : 'stringValue')
    ..a<$fixnum.Int64>(3, _omitFieldNames ? '' : 'intValue', $pb.PbFieldType.OS6,
        defaultOrMaker: $fixnum.Int64.ZERO)
    ..aOB(4, _omitFieldNames ? '' : 'boolValue')
    ..a<$core.List<$core.int>>(5, _omitFieldNames ? '' : 'bytesValue', $pb.PbFieldType.OY)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Arg clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Arg copyWith(void Function(Arg) updates) =>
      super.copyWith((message) => updates(message as Arg)) as Arg;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use Arg() / Arg.new instead')
  static Arg create() => Arg._();
  static $pb.GeneratedMessage $_createMessage() => Arg._();
  @$core.override
  Arg createEmptyInstance() => Arg._();
  @$core.pragma('dart2js:noInline')
  static Arg getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<Arg>(Arg.$_createMessage);
  static Arg? _defaultInstance;

  @$pb.TagNumber(2)
  @$pb.TagNumber(3)
  @$pb.TagNumber(4)
  @$pb.TagNumber(5)
  Arg_Value whichValue() => _Arg_ValueByTag[$_whichOneof(0)]!;
  @$pb.TagNumber(2)
  @$pb.TagNumber(3)
  @$pb.TagNumber(4)
  @$pb.TagNumber(5)
  void clearValue() => $_clearField($_whichOneof(0));

  @$pb.TagNumber(1)
  $core.String get name => $_getSZ(0);
  @$pb.TagNumber(1)
  set name($core.String value) => $_setString(0, value);
  @$pb.TagNumber(1)
  $core.bool hasName() => $_has(0);
  @$pb.TagNumber(1)
  void clearName() => $_clearField(1);

  @$pb.TagNumber(2)
  $core.String get stringValue => $_getSZ(1);
  @$pb.TagNumber(2)
  set stringValue($core.String value) => $_setString(1, value);
  @$pb.TagNumber(2)
  $core.bool hasStringValue() => $_has(1);
  @$pb.TagNumber(2)
  void clearStringValue() => $_clearField(2);

  @$pb.TagNumber(3)
  $fixnum.Int64 get intValue => $_getI64(2);
  @$pb.TagNumber(3)
  set intValue($fixnum.Int64 value) => $_setInt64(2, value);
  @$pb.TagNumber(3)
  $core.bool hasIntValue() => $_has(2);
  @$pb.TagNumber(3)
  void clearIntValue() => $_clearField(3);

  @$pb.TagNumber(4)
  $core.bool get boolValue => $_getBF(3);
  @$pb.TagNumber(4)
  set boolValue($core.bool value) => $_setBool(3, value);
  @$pb.TagNumber(4)
  $core.bool hasBoolValue() => $_has(3);
  @$pb.TagNumber(4)
  void clearBoolValue() => $_clearField(4);

  @$pb.TagNumber(5)
  $core.List<$core.int> get bytesValue => $_getN(4);
  @$pb.TagNumber(5)
  set bytesValue($core.List<$core.int> value) => $_setBytes(4, value);
  @$pb.TagNumber(5)
  $core.bool hasBytesValue() => $_has(4);
  @$pb.TagNumber(5)
  void clearBytesValue() => $_clearField(5);
}

/// Fields every Command and Plan carries. source_node is never on the wire.
class RequestMeta extends $pb.GeneratedMessage {
  factory RequestMeta({
    $core.List<$core.int>? id,
    $core.int? protocolVersion,
    $core.List<$core.int>? targetNode,
    $core.List<$core.int>? freshnessToken,
    $core.String? userId,
    AuthMethod? authMethod,
    Origin? origin,
    $fixnum.Int64? issuedAtUnixMs,
    $core.bool? dryRun,
  }) {
    final result = RequestMeta._();
    if (id != null) result.id = id;
    if (protocolVersion != null) result.protocolVersion = protocolVersion;
    if (targetNode != null) result.targetNode = targetNode;
    if (freshnessToken != null) result.freshnessToken = freshnessToken;
    if (userId != null) result.userId = userId;
    if (authMethod != null) result.authMethod = authMethod;
    if (origin != null) result.origin = origin;
    if (issuedAtUnixMs != null) result.issuedAtUnixMs = issuedAtUnixMs;
    if (dryRun != null) result.dryRun = dryRun;
    return result;
  }

  RequestMeta._();

  factory RequestMeta.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      RequestMeta()..mergeFromBuffer(data, registry);
  factory RequestMeta.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      RequestMeta()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'RequestMeta',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: RequestMeta.$_createMessage)
    ..a<$core.List<$core.int>>(1, _omitFieldNames ? '' : 'id', $pb.PbFieldType.OY)
    ..aI(2, _omitFieldNames ? '' : 'protocolVersion', fieldType: $pb.PbFieldType.OU3)
    ..a<$core.List<$core.int>>(3, _omitFieldNames ? '' : 'targetNode', $pb.PbFieldType.OY)
    ..a<$core.List<$core.int>>(4, _omitFieldNames ? '' : 'freshnessToken', $pb.PbFieldType.OY)
    ..aOS(5, _omitFieldNames ? '' : 'userId')
    ..aE<AuthMethod>(6, _omitFieldNames ? '' : 'authMethod', enumValues: AuthMethod.values)
    ..aE<Origin>(7, _omitFieldNames ? '' : 'origin', enumValues: Origin.values)
    ..a<$fixnum.Int64>(8, _omitFieldNames ? '' : 'issuedAtUnixMs', $pb.PbFieldType.OU6,
        defaultOrMaker: $fixnum.Int64.ZERO)
    ..aOB(9, _omitFieldNames ? '' : 'dryRun')
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  RequestMeta clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  RequestMeta copyWith(void Function(RequestMeta) updates) =>
      super.copyWith((message) => updates(message as RequestMeta)) as RequestMeta;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use RequestMeta() / RequestMeta.new instead')
  static RequestMeta create() => RequestMeta._();
  static $pb.GeneratedMessage $_createMessage() => RequestMeta._();
  @$core.override
  RequestMeta createEmptyInstance() => RequestMeta._();
  @$core.pragma('dart2js:noInline')
  static RequestMeta getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<RequestMeta>(RequestMeta.$_createMessage);
  static RequestMeta? _defaultInstance;

  @$pb.TagNumber(1)
  $core.List<$core.int> get id => $_getN(0);
  @$pb.TagNumber(1)
  set id($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasId() => $_has(0);
  @$pb.TagNumber(1)
  void clearId() => $_clearField(1);

  @$pb.TagNumber(2)
  $core.int get protocolVersion => $_getIZ(1);
  @$pb.TagNumber(2)
  set protocolVersion($core.int value) => $_setUnsignedInt32(1, value);
  @$pb.TagNumber(2)
  $core.bool hasProtocolVersion() => $_has(1);
  @$pb.TagNumber(2)
  void clearProtocolVersion() => $_clearField(2);

  @$pb.TagNumber(3)
  $core.List<$core.int> get targetNode => $_getN(2);
  @$pb.TagNumber(3)
  set targetNode($core.List<$core.int> value) => $_setBytes(2, value);
  @$pb.TagNumber(3)
  $core.bool hasTargetNode() => $_has(2);
  @$pb.TagNumber(3)
  void clearTargetNode() => $_clearField(3);

  @$pb.TagNumber(4)
  $core.List<$core.int> get freshnessToken => $_getN(3);
  @$pb.TagNumber(4)
  set freshnessToken($core.List<$core.int> value) => $_setBytes(3, value);
  @$pb.TagNumber(4)
  $core.bool hasFreshnessToken() => $_has(3);
  @$pb.TagNumber(4)
  void clearFreshnessToken() => $_clearField(4);

  @$pb.TagNumber(5)
  $core.String get userId => $_getSZ(4);
  @$pb.TagNumber(5)
  set userId($core.String value) => $_setString(4, value);
  @$pb.TagNumber(5)
  $core.bool hasUserId() => $_has(4);
  @$pb.TagNumber(5)
  void clearUserId() => $_clearField(5);

  @$pb.TagNumber(6)
  AuthMethod get authMethod => $_getN(5);
  @$pb.TagNumber(6)
  set authMethod(AuthMethod value) => $_setField(6, value);
  @$pb.TagNumber(6)
  $core.bool hasAuthMethod() => $_has(5);
  @$pb.TagNumber(6)
  void clearAuthMethod() => $_clearField(6);

  @$pb.TagNumber(7)
  Origin get origin => $_getN(6);
  @$pb.TagNumber(7)
  set origin(Origin value) => $_setField(7, value);
  @$pb.TagNumber(7)
  $core.bool hasOrigin() => $_has(6);
  @$pb.TagNumber(7)
  void clearOrigin() => $_clearField(7);

  @$pb.TagNumber(8)
  $fixnum.Int64 get issuedAtUnixMs => $_getI64(7);
  @$pb.TagNumber(8)
  set issuedAtUnixMs($fixnum.Int64 value) => $_setInt64(7, value);
  @$pb.TagNumber(8)
  $core.bool hasIssuedAtUnixMs() => $_has(7);
  @$pb.TagNumber(8)
  void clearIssuedAtUnixMs() => $_clearField(8);

  @$pb.TagNumber(9)
  $core.bool get dryRun => $_getBF(8);
  @$pb.TagNumber(9)
  set dryRun($core.bool value) => $_setBool(8, value);
  @$pb.TagNumber(9)
  $core.bool hasDryRun() => $_has(8);
  @$pb.TagNumber(9)
  void clearDryRun() => $_clearField(9);
}

class Command extends $pb.GeneratedMessage {
  factory Command({
    RequestMeta? meta,
    $core.List<$core.int>? batchId,
    $core.String? capability,
    $core.Iterable<Arg>? args,
  }) {
    final result = Command._();
    if (meta != null) result.meta = meta;
    if (batchId != null) result.batchId = batchId;
    if (capability != null) result.capability = capability;
    if (args != null) result.args.addAll(args);
    return result;
  }

  Command._();

  factory Command.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Command()..mergeFromBuffer(data, registry);
  factory Command.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Command()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'Command',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: Command.$_createMessage)
    ..aOM<RequestMeta>(1, _omitFieldNames ? '' : 'meta', subBuilder: RequestMeta.$_createMessage)
    ..a<$core.List<$core.int>>(2, _omitFieldNames ? '' : 'batchId', $pb.PbFieldType.OY)
    ..aOS(3, _omitFieldNames ? '' : 'capability')
    ..pPM<Arg>(4, _omitFieldNames ? '' : 'args', subBuilder: Arg.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Command clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Command copyWith(void Function(Command) updates) =>
      super.copyWith((message) => updates(message as Command)) as Command;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use Command() / Command.new instead')
  static Command create() => Command._();
  static $pb.GeneratedMessage $_createMessage() => Command._();
  @$core.override
  Command createEmptyInstance() => Command._();
  @$core.pragma('dart2js:noInline')
  static Command getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<Command>(Command.$_createMessage);
  static Command? _defaultInstance;

  @$pb.TagNumber(1)
  RequestMeta get meta => $_getN(0);
  @$pb.TagNumber(1)
  set meta(RequestMeta value) => $_setField(1, value);
  @$pb.TagNumber(1)
  $core.bool hasMeta() => $_has(0);
  @$pb.TagNumber(1)
  void clearMeta() => $_clearField(1);
  @$pb.TagNumber(1)
  RequestMeta ensureMeta() => $_ensure(0);

  @$pb.TagNumber(2)
  $core.List<$core.int> get batchId => $_getN(1);
  @$pb.TagNumber(2)
  set batchId($core.List<$core.int> value) => $_setBytes(1, value);
  @$pb.TagNumber(2)
  $core.bool hasBatchId() => $_has(1);
  @$pb.TagNumber(2)
  void clearBatchId() => $_clearField(2);

  @$pb.TagNumber(3)
  $core.String get capability => $_getSZ(2);
  @$pb.TagNumber(3)
  set capability($core.String value) => $_setString(2, value);
  @$pb.TagNumber(3)
  $core.bool hasCapability() => $_has(2);
  @$pb.TagNumber(3)
  void clearCapability() => $_clearField(3);

  @$pb.TagNumber(4)
  $pb.PbList<Arg> get args => $_getList(3);
}

class Step extends $pb.GeneratedMessage {
  factory Step({
    $core.String? capability,
    $core.Iterable<Arg>? args,
  }) {
    final result = Step._();
    if (capability != null) result.capability = capability;
    if (args != null) result.args.addAll(args);
    return result;
  }

  Step._();

  factory Step.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Step()..mergeFromBuffer(data, registry);
  factory Step.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Step()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'Step',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: Step.$_createMessage)
    ..aOS(1, _omitFieldNames ? '' : 'capability')
    ..pPM<Arg>(2, _omitFieldNames ? '' : 'args', subBuilder: Arg.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Step clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Step copyWith(void Function(Step) updates) =>
      super.copyWith((message) => updates(message as Step)) as Step;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use Step() / Step.new instead')
  static Step create() => Step._();
  static $pb.GeneratedMessage $_createMessage() => Step._();
  @$core.override
  Step createEmptyInstance() => Step._();
  @$core.pragma('dart2js:noInline')
  static Step getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<Step>(Step.$_createMessage);
  static Step? _defaultInstance;

  @$pb.TagNumber(1)
  $core.String get capability => $_getSZ(0);
  @$pb.TagNumber(1)
  set capability($core.String value) => $_setString(0, value);
  @$pb.TagNumber(1)
  $core.bool hasCapability() => $_has(0);
  @$pb.TagNumber(1)
  void clearCapability() => $_clearField(1);

  @$pb.TagNumber(2)
  $pb.PbList<Arg> get args => $_getList(1);
}

class Plan extends $pb.GeneratedMessage {
  factory Plan({
    RequestMeta? meta,
    $core.Iterable<Step>? steps,
  }) {
    final result = Plan._();
    if (meta != null) result.meta = meta;
    if (steps != null) result.steps.addAll(steps);
    return result;
  }

  Plan._();

  factory Plan.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Plan()..mergeFromBuffer(data, registry);
  factory Plan.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Plan()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'Plan',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: Plan.$_createMessage)
    ..aOM<RequestMeta>(1, _omitFieldNames ? '' : 'meta', subBuilder: RequestMeta.$_createMessage)
    ..pPM<Step>(2, _omitFieldNames ? '' : 'steps', subBuilder: Step.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Plan clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Plan copyWith(void Function(Plan) updates) =>
      super.copyWith((message) => updates(message as Plan)) as Plan;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use Plan() / Plan.new instead')
  static Plan create() => Plan._();
  static $pb.GeneratedMessage $_createMessage() => Plan._();
  @$core.override
  Plan createEmptyInstance() => Plan._();
  @$core.pragma('dart2js:noInline')
  static Plan getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<Plan>(Plan.$_createMessage);
  static Plan? _defaultInstance;

  @$pb.TagNumber(1)
  RequestMeta get meta => $_getN(0);
  @$pb.TagNumber(1)
  set meta(RequestMeta value) => $_setField(1, value);
  @$pb.TagNumber(1)
  $core.bool hasMeta() => $_has(0);
  @$pb.TagNumber(1)
  void clearMeta() => $_clearField(1);
  @$pb.TagNumber(1)
  RequestMeta ensureMeta() => $_ensure(0);

  @$pb.TagNumber(2)
  $pb.PbList<Step> get steps => $_getList(1);
}

class ConfirmationRequest extends $pb.GeneratedMessage {
  factory ConfirmationRequest({
    $core.List<$core.int>? challengeId,
    $core.List<$core.int>? requestId,
    ChallengeKind? kind,
    $core.Iterable<Step>? steps,
    $core.int? ttlMs,
  }) {
    final result = ConfirmationRequest._();
    if (challengeId != null) result.challengeId = challengeId;
    if (requestId != null) result.requestId = requestId;
    if (kind != null) result.kind = kind;
    if (steps != null) result.steps.addAll(steps);
    if (ttlMs != null) result.ttlMs = ttlMs;
    return result;
  }

  ConfirmationRequest._();

  factory ConfirmationRequest.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      ConfirmationRequest()..mergeFromBuffer(data, registry);
  factory ConfirmationRequest.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      ConfirmationRequest()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'ConfirmationRequest',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: ConfirmationRequest.$_createMessage)
    ..a<$core.List<$core.int>>(1, _omitFieldNames ? '' : 'challengeId', $pb.PbFieldType.OY)
    ..a<$core.List<$core.int>>(2, _omitFieldNames ? '' : 'requestId', $pb.PbFieldType.OY)
    ..aE<ChallengeKind>(3, _omitFieldNames ? '' : 'kind', enumValues: ChallengeKind.values)
    ..pPM<Step>(4, _omitFieldNames ? '' : 'steps', subBuilder: Step.$_createMessage)
    ..aI(5, _omitFieldNames ? '' : 'ttlMs', fieldType: $pb.PbFieldType.OU3)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  ConfirmationRequest clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  ConfirmationRequest copyWith(void Function(ConfirmationRequest) updates) =>
      super.copyWith((message) => updates(message as ConfirmationRequest)) as ConfirmationRequest;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use ConfirmationRequest() / ConfirmationRequest.new instead')
  static ConfirmationRequest create() => ConfirmationRequest._();
  static $pb.GeneratedMessage $_createMessage() => ConfirmationRequest._();
  @$core.override
  ConfirmationRequest createEmptyInstance() => ConfirmationRequest._();
  @$core.pragma('dart2js:noInline')
  static ConfirmationRequest getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<ConfirmationRequest>(ConfirmationRequest.$_createMessage);
  static ConfirmationRequest? _defaultInstance;

  @$pb.TagNumber(1)
  $core.List<$core.int> get challengeId => $_getN(0);
  @$pb.TagNumber(1)
  set challengeId($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasChallengeId() => $_has(0);
  @$pb.TagNumber(1)
  void clearChallengeId() => $_clearField(1);

  @$pb.TagNumber(2)
  $core.List<$core.int> get requestId => $_getN(1);
  @$pb.TagNumber(2)
  set requestId($core.List<$core.int> value) => $_setBytes(1, value);
  @$pb.TagNumber(2)
  $core.bool hasRequestId() => $_has(1);
  @$pb.TagNumber(2)
  void clearRequestId() => $_clearField(2);

  @$pb.TagNumber(3)
  ChallengeKind get kind => $_getN(2);
  @$pb.TagNumber(3)
  set kind(ChallengeKind value) => $_setField(3, value);
  @$pb.TagNumber(3)
  $core.bool hasKind() => $_has(2);
  @$pb.TagNumber(3)
  void clearKind() => $_clearField(3);

  @$pb.TagNumber(4)
  $pb.PbList<Step> get steps => $_getList(3);

  @$pb.TagNumber(5)
  $core.int get ttlMs => $_getIZ(4);
  @$pb.TagNumber(5)
  set ttlMs($core.int value) => $_setUnsignedInt32(4, value);
  @$pb.TagNumber(5)
  $core.bool hasTtlMs() => $_has(4);
  @$pb.TagNumber(5)
  void clearTtlMs() => $_clearField(5);
}

/// Carries no freshness token.
class ConfirmationReply extends $pb.GeneratedMessage {
  factory ConfirmationReply({
    $core.List<$core.int>? challengeId,
    $core.bool? approved,
    $core.String? otp,
  }) {
    final result = ConfirmationReply._();
    if (challengeId != null) result.challengeId = challengeId;
    if (approved != null) result.approved = approved;
    if (otp != null) result.otp = otp;
    return result;
  }

  ConfirmationReply._();

  factory ConfirmationReply.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      ConfirmationReply()..mergeFromBuffer(data, registry);
  factory ConfirmationReply.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      ConfirmationReply()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'ConfirmationReply',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: ConfirmationReply.$_createMessage)
    ..a<$core.List<$core.int>>(1, _omitFieldNames ? '' : 'challengeId', $pb.PbFieldType.OY)
    ..aOB(2, _omitFieldNames ? '' : 'approved')
    ..aOS(3, _omitFieldNames ? '' : 'otp')
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  ConfirmationReply clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  ConfirmationReply copyWith(void Function(ConfirmationReply) updates) =>
      super.copyWith((message) => updates(message as ConfirmationReply)) as ConfirmationReply;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use ConfirmationReply() / ConfirmationReply.new instead')
  static ConfirmationReply create() => ConfirmationReply._();
  static $pb.GeneratedMessage $_createMessage() => ConfirmationReply._();
  @$core.override
  ConfirmationReply createEmptyInstance() => ConfirmationReply._();
  @$core.pragma('dart2js:noInline')
  static ConfirmationReply getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<ConfirmationReply>(ConfirmationReply.$_createMessage);
  static ConfirmationReply? _defaultInstance;

  @$pb.TagNumber(1)
  $core.List<$core.int> get challengeId => $_getN(0);
  @$pb.TagNumber(1)
  set challengeId($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasChallengeId() => $_has(0);
  @$pb.TagNumber(1)
  void clearChallengeId() => $_clearField(1);

  @$pb.TagNumber(2)
  $core.bool get approved => $_getBF(1);
  @$pb.TagNumber(2)
  set approved($core.bool value) => $_setBool(1, value);
  @$pb.TagNumber(2)
  $core.bool hasApproved() => $_has(1);
  @$pb.TagNumber(2)
  void clearApproved() => $_clearField(2);

  @$pb.TagNumber(3)
  $core.String get otp => $_getSZ(2);
  @$pb.TagNumber(3)
  set otp($core.String value) => $_setString(2, value);
  @$pb.TagNumber(3)
  $core.bool hasOtp() => $_has(2);
  @$pb.TagNumber(3)
  void clearOtp() => $_clearField(3);
}

class Progress extends $pb.GeneratedMessage {
  factory Progress({
    $core.List<$core.int>? requestId,
    ProgressState? state,
    $core.int? stepIndex,
  }) {
    final result = Progress._();
    if (requestId != null) result.requestId = requestId;
    if (state != null) result.state = state;
    if (stepIndex != null) result.stepIndex = stepIndex;
    return result;
  }

  Progress._();

  factory Progress.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Progress()..mergeFromBuffer(data, registry);
  factory Progress.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Progress()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'Progress',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: Progress.$_createMessage)
    ..a<$core.List<$core.int>>(1, _omitFieldNames ? '' : 'requestId', $pb.PbFieldType.OY)
    ..aE<ProgressState>(2, _omitFieldNames ? '' : 'state', enumValues: ProgressState.values)
    ..aI(3, _omitFieldNames ? '' : 'stepIndex', fieldType: $pb.PbFieldType.OU3)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Progress clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Progress copyWith(void Function(Progress) updates) =>
      super.copyWith((message) => updates(message as Progress)) as Progress;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use Progress() / Progress.new instead')
  static Progress create() => Progress._();
  static $pb.GeneratedMessage $_createMessage() => Progress._();
  @$core.override
  Progress createEmptyInstance() => Progress._();
  @$core.pragma('dart2js:noInline')
  static Progress getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<Progress>(Progress.$_createMessage);
  static Progress? _defaultInstance;

  @$pb.TagNumber(1)
  $core.List<$core.int> get requestId => $_getN(0);
  @$pb.TagNumber(1)
  set requestId($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasRequestId() => $_has(0);
  @$pb.TagNumber(1)
  void clearRequestId() => $_clearField(1);

  @$pb.TagNumber(2)
  ProgressState get state => $_getN(1);
  @$pb.TagNumber(2)
  set state(ProgressState value) => $_setField(2, value);
  @$pb.TagNumber(2)
  $core.bool hasState() => $_has(1);
  @$pb.TagNumber(2)
  void clearState() => $_clearField(2);

  @$pb.TagNumber(3)
  $core.int get stepIndex => $_getIZ(2);
  @$pb.TagNumber(3)
  set stepIndex($core.int value) => $_setUnsignedInt32(2, value);
  @$pb.TagNumber(3)
  $core.bool hasStepIndex() => $_has(2);
  @$pb.TagNumber(3)
  void clearStepIndex() => $_clearField(3);
}

class FileEntry extends $pb.GeneratedMessage {
  factory FileEntry({
    $core.List<$core.int>? fileRef,
    $core.String? name,
    $fixnum.Int64? size,
    $fixnum.Int64? modifiedUnixMs,
  }) {
    final result = FileEntry._();
    if (fileRef != null) result.fileRef = fileRef;
    if (name != null) result.name = name;
    if (size != null) result.size = size;
    if (modifiedUnixMs != null) result.modifiedUnixMs = modifiedUnixMs;
    return result;
  }

  FileEntry._();

  factory FileEntry.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      FileEntry()..mergeFromBuffer(data, registry);
  factory FileEntry.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      FileEntry()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'FileEntry',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: FileEntry.$_createMessage)
    ..a<$core.List<$core.int>>(1, _omitFieldNames ? '' : 'fileRef', $pb.PbFieldType.OY)
    ..aOS(2, _omitFieldNames ? '' : 'name')
    ..a<$fixnum.Int64>(3, _omitFieldNames ? '' : 'size', $pb.PbFieldType.OU6,
        defaultOrMaker: $fixnum.Int64.ZERO)
    ..a<$fixnum.Int64>(4, _omitFieldNames ? '' : 'modifiedUnixMs', $pb.PbFieldType.OS6,
        defaultOrMaker: $fixnum.Int64.ZERO)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  FileEntry clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  FileEntry copyWith(void Function(FileEntry) updates) =>
      super.copyWith((message) => updates(message as FileEntry)) as FileEntry;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use FileEntry() / FileEntry.new instead')
  static FileEntry create() => FileEntry._();
  static $pb.GeneratedMessage $_createMessage() => FileEntry._();
  @$core.override
  FileEntry createEmptyInstance() => FileEntry._();
  @$core.pragma('dart2js:noInline')
  static FileEntry getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<FileEntry>(FileEntry.$_createMessage);
  static FileEntry? _defaultInstance;

  @$pb.TagNumber(1)
  $core.List<$core.int> get fileRef => $_getN(0);
  @$pb.TagNumber(1)
  set fileRef($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasFileRef() => $_has(0);
  @$pb.TagNumber(1)
  void clearFileRef() => $_clearField(1);

  @$pb.TagNumber(2)
  $core.String get name => $_getSZ(1);
  @$pb.TagNumber(2)
  set name($core.String value) => $_setString(1, value);
  @$pb.TagNumber(2)
  $core.bool hasName() => $_has(1);
  @$pb.TagNumber(2)
  void clearName() => $_clearField(2);

  @$pb.TagNumber(3)
  $fixnum.Int64 get size => $_getI64(2);
  @$pb.TagNumber(3)
  set size($fixnum.Int64 value) => $_setInt64(2, value);
  @$pb.TagNumber(3)
  $core.bool hasSize() => $_has(2);
  @$pb.TagNumber(3)
  void clearSize() => $_clearField(3);

  @$pb.TagNumber(4)
  $fixnum.Int64 get modifiedUnixMs => $_getI64(3);
  @$pb.TagNumber(4)
  set modifiedUnixMs($fixnum.Int64 value) => $_setInt64(3, value);
  @$pb.TagNumber(4)
  $core.bool hasModifiedUnixMs() => $_has(3);
  @$pb.TagNumber(4)
  void clearModifiedUnixMs() => $_clearField(4);
}

class Result extends $pb.GeneratedMessage {
  factory Result({
    $core.List<$core.int>? requestId,
    Status? status,
    $core.Iterable<Arg>? values,
    $core.Iterable<FileEntry>? files,
    $core.Iterable<Choice>? items,
    $core.Iterable<$core.List<$core.int>>? pendingRequestIds,
  }) {
    final result = Result._();
    if (requestId != null) result.requestId = requestId;
    if (status != null) result.status = status;
    if (values != null) result.values.addAll(values);
    if (files != null) result.files.addAll(files);
    if (items != null) result.items.addAll(items);
    if (pendingRequestIds != null) result.pendingRequestIds.addAll(pendingRequestIds);
    return result;
  }

  Result._();

  factory Result.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Result()..mergeFromBuffer(data, registry);
  factory Result.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Result()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'Result',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: Result.$_createMessage)
    ..a<$core.List<$core.int>>(1, _omitFieldNames ? '' : 'requestId', $pb.PbFieldType.OY)
    ..aE<Status>(2, _omitFieldNames ? '' : 'status', enumValues: Status.values)
    ..pPM<Arg>(3, _omitFieldNames ? '' : 'values', subBuilder: Arg.$_createMessage)
    ..pPM<FileEntry>(4, _omitFieldNames ? '' : 'files', subBuilder: FileEntry.$_createMessage)
    ..pPM<Choice>(5, _omitFieldNames ? '' : 'items', subBuilder: Choice.$_createMessage)
    ..p<$core.List<$core.int>>(6, _omitFieldNames ? '' : 'pendingRequestIds', $pb.PbFieldType.PY)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Result clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Result copyWith(void Function(Result) updates) =>
      super.copyWith((message) => updates(message as Result)) as Result;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use Result() / Result.new instead')
  static Result create() => Result._();
  static $pb.GeneratedMessage $_createMessage() => Result._();
  @$core.override
  Result createEmptyInstance() => Result._();
  @$core.pragma('dart2js:noInline')
  static Result getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<Result>(Result.$_createMessage);
  static Result? _defaultInstance;

  @$pb.TagNumber(1)
  $core.List<$core.int> get requestId => $_getN(0);
  @$pb.TagNumber(1)
  set requestId($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasRequestId() => $_has(0);
  @$pb.TagNumber(1)
  void clearRequestId() => $_clearField(1);

  @$pb.TagNumber(2)
  Status get status => $_getN(1);
  @$pb.TagNumber(2)
  set status(Status value) => $_setField(2, value);
  @$pb.TagNumber(2)
  $core.bool hasStatus() => $_has(1);
  @$pb.TagNumber(2)
  void clearStatus() => $_clearField(2);

  @$pb.TagNumber(3)
  $pb.PbList<Arg> get values => $_getList(2);

  @$pb.TagNumber(4)
  $pb.PbList<FileEntry> get files => $_getList(3);

  @$pb.TagNumber(5)
  $pb.PbList<Choice> get items => $_getList(4);

  @$pb.TagNumber(6)
  $pb.PbList<$core.List<$core.int>> get pendingRequestIds => $_getList(5);
}

class Error extends $pb.GeneratedMessage {
  factory Error({
    $core.List<$core.int>? requestId,
    ErrorCode? code,
    $core.String? message,
  }) {
    final result = Error._();
    if (requestId != null) result.requestId = requestId;
    if (code != null) result.code = code;
    if (message != null) result.message = message;
    return result;
  }

  Error._();

  factory Error.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Error()..mergeFromBuffer(data, registry);
  factory Error.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Error()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'Error',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: Error.$_createMessage)
    ..a<$core.List<$core.int>>(1, _omitFieldNames ? '' : 'requestId', $pb.PbFieldType.OY)
    ..aE<ErrorCode>(2, _omitFieldNames ? '' : 'code', enumValues: ErrorCode.values)
    ..aOS(3, _omitFieldNames ? '' : 'message')
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Error clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Error copyWith(void Function(Error) updates) =>
      super.copyWith((message) => updates(message as Error)) as Error;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use Error() / Error.new instead')
  static Error create() => Error._();
  static $pb.GeneratedMessage $_createMessage() => Error._();
  @$core.override
  Error createEmptyInstance() => Error._();
  @$core.pragma('dart2js:noInline')
  static Error getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<Error>(Error.$_createMessage);
  static Error? _defaultInstance;

  @$pb.TagNumber(1)
  $core.List<$core.int> get requestId => $_getN(0);
  @$pb.TagNumber(1)
  set requestId($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasRequestId() => $_has(0);
  @$pb.TagNumber(1)
  void clearRequestId() => $_clearField(1);

  @$pb.TagNumber(2)
  ErrorCode get code => $_getN(1);
  @$pb.TagNumber(2)
  set code(ErrorCode value) => $_setField(2, value);
  @$pb.TagNumber(2)
  $core.bool hasCode() => $_has(1);
  @$pb.TagNumber(2)
  void clearCode() => $_clearField(2);

  @$pb.TagNumber(3)
  $core.String get message => $_getSZ(2);
  @$pb.TagNumber(3)
  set message($core.String value) => $_setString(2, value);
  @$pb.TagNumber(3)
  $core.bool hasMessage() => $_has(2);
  @$pb.TagNumber(3)
  void clearMessage() => $_clearField(3);
}

enum Cancel_What { requestId, batchId, notSet }

/// Matched on the session's controller node_id plus the id.
class Cancel extends $pb.GeneratedMessage {
  factory Cancel({
    $core.List<$core.int>? requestId,
    $core.List<$core.int>? batchId,
  }) {
    final result = Cancel._();
    if (requestId != null) result.requestId = requestId;
    if (batchId != null) result.batchId = batchId;
    return result;
  }

  Cancel._();

  factory Cancel.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Cancel()..mergeFromBuffer(data, registry);
  factory Cancel.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Cancel()..mergeFromJson(json, registry);

  static const $core.Map<$core.int, Cancel_What> _Cancel_WhatByTag = {
    1: Cancel_What.requestId,
    2: Cancel_What.batchId,
    0: Cancel_What.notSet
  };
  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'Cancel',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: Cancel.$_createMessage)
    ..oo(0, [1, 2])
    ..a<$core.List<$core.int>>(1, _omitFieldNames ? '' : 'requestId', $pb.PbFieldType.OY)
    ..a<$core.List<$core.int>>(2, _omitFieldNames ? '' : 'batchId', $pb.PbFieldType.OY)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Cancel clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Cancel copyWith(void Function(Cancel) updates) =>
      super.copyWith((message) => updates(message as Cancel)) as Cancel;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use Cancel() / Cancel.new instead')
  static Cancel create() => Cancel._();
  static $pb.GeneratedMessage $_createMessage() => Cancel._();
  @$core.override
  Cancel createEmptyInstance() => Cancel._();
  @$core.pragma('dart2js:noInline')
  static Cancel getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<Cancel>(Cancel.$_createMessage);
  static Cancel? _defaultInstance;

  @$pb.TagNumber(1)
  @$pb.TagNumber(2)
  Cancel_What whichWhat() => _Cancel_WhatByTag[$_whichOneof(0)]!;
  @$pb.TagNumber(1)
  @$pb.TagNumber(2)
  void clearWhat() => $_clearField($_whichOneof(0));

  @$pb.TagNumber(1)
  $core.List<$core.int> get requestId => $_getN(0);
  @$pb.TagNumber(1)
  set requestId($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasRequestId() => $_has(0);
  @$pb.TagNumber(1)
  void clearRequestId() => $_clearField(1);

  @$pb.TagNumber(2)
  $core.List<$core.int> get batchId => $_getN(1);
  @$pb.TagNumber(2)
  set batchId($core.List<$core.int> value) => $_setBytes(1, value);
  @$pb.TagNumber(2)
  $core.bool hasBatchId() => $_has(1);
  @$pb.TagNumber(2)
  void clearBatchId() => $_clearField(2);
}

class Event extends $pb.GeneratedMessage {
  factory Event({
    $core.String? name,
    $core.Iterable<Arg>? values,
  }) {
    final result = Event._();
    if (name != null) result.name = name;
    if (values != null) result.values.addAll(values);
    return result;
  }

  Event._();

  factory Event.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Event()..mergeFromBuffer(data, registry);
  factory Event.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Event()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'Event',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: Event.$_createMessage)
    ..aOS(1, _omitFieldNames ? '' : 'name')
    ..pPM<Arg>(2, _omitFieldNames ? '' : 'values', subBuilder: Arg.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Event clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Event copyWith(void Function(Event) updates) =>
      super.copyWith((message) => updates(message as Event)) as Event;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use Event() / Event.new instead')
  static Event create() => Event._();
  static $pb.GeneratedMessage $_createMessage() => Event._();
  @$core.override
  Event createEmptyInstance() => Event._();
  @$core.pragma('dart2js:noInline')
  static Event getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<Event>(Event.$_createMessage);
  static Event? _defaultInstance;

  @$pb.TagNumber(1)
  $core.String get name => $_getSZ(0);
  @$pb.TagNumber(1)
  set name($core.String value) => $_setString(0, value);
  @$pb.TagNumber(1)
  $core.bool hasName() => $_has(0);
  @$pb.TagNumber(1)
  void clearName() => $_clearField(1);

  @$pb.TagNumber(2)
  $pb.PbList<Arg> get values => $_getList(1);
}

class TokenRefresh extends $pb.GeneratedMessage {
  factory TokenRefresh() => TokenRefresh._();

  TokenRefresh._();

  factory TokenRefresh.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      TokenRefresh()..mergeFromBuffer(data, registry);
  factory TokenRefresh.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      TokenRefresh()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'TokenRefresh',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: TokenRefresh.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  TokenRefresh clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  TokenRefresh copyWith(void Function(TokenRefresh) updates) =>
      super.copyWith((message) => updates(message as TokenRefresh)) as TokenRefresh;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use TokenRefresh() / TokenRefresh.new instead')
  static TokenRefresh create() => TokenRefresh._();
  static $pb.GeneratedMessage $_createMessage() => TokenRefresh._();
  @$core.override
  TokenRefresh createEmptyInstance() => TokenRefresh._();
  @$core.pragma('dart2js:noInline')
  static TokenRefresh getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<TokenRefresh>(TokenRefresh.$_createMessage);
  static TokenRefresh? _defaultInstance;
}

class Ping extends $pb.GeneratedMessage {
  factory Ping() => Ping._();

  Ping._();

  factory Ping.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Ping()..mergeFromBuffer(data, registry);
  factory Ping.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Ping()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'Ping',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: Ping.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Ping clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Ping copyWith(void Function(Ping) updates) =>
      super.copyWith((message) => updates(message as Ping)) as Ping;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use Ping() / Ping.new instead')
  static Ping create() => Ping._();
  static $pb.GeneratedMessage $_createMessage() => Ping._();
  @$core.override
  Ping createEmptyInstance() => Ping._();
  @$core.pragma('dart2js:noInline')
  static Ping getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<Ping>(Ping.$_createMessage);
  static Ping? _defaultInstance;
}

class Pong extends $pb.GeneratedMessage {
  factory Pong() => Pong._();

  Pong._();

  factory Pong.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Pong()..mergeFromBuffer(data, registry);
  factory Pong.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      Pong()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'Pong',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: Pong.$_createMessage)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Pong clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  Pong copyWith(void Function(Pong) updates) =>
      super.copyWith((message) => updates(message as Pong)) as Pong;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use Pong() / Pong.new instead')
  static Pong create() => Pong._();
  static $pb.GeneratedMessage $_createMessage() => Pong._();
  @$core.override
  Pong createEmptyInstance() => Pong._();
  @$core.pragma('dart2js:noInline')
  static Pong getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<Pong>(Pong.$_createMessage);
  static Pong? _defaultInstance;
}

class SasCommit extends $pb.GeneratedMessage {
  factory SasCommit({
    $core.List<$core.int>? commit,
  }) {
    final result = SasCommit._();
    if (commit != null) result.commit = commit;
    return result;
  }

  SasCommit._();

  factory SasCommit.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      SasCommit()..mergeFromBuffer(data, registry);
  factory SasCommit.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      SasCommit()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'SasCommit',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: SasCommit.$_createMessage)
    ..a<$core.List<$core.int>>(1, _omitFieldNames ? '' : 'commit', $pb.PbFieldType.OY)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  SasCommit clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  SasCommit copyWith(void Function(SasCommit) updates) =>
      super.copyWith((message) => updates(message as SasCommit)) as SasCommit;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use SasCommit() / SasCommit.new instead')
  static SasCommit create() => SasCommit._();
  static $pb.GeneratedMessage $_createMessage() => SasCommit._();
  @$core.override
  SasCommit createEmptyInstance() => SasCommit._();
  @$core.pragma('dart2js:noInline')
  static SasCommit getDefault() =>
      _defaultInstance ??= $pb.GeneratedMessage.$_defaultFor<SasCommit>(SasCommit.$_createMessage);
  static SasCommit? _defaultInstance;

  @$pb.TagNumber(1)
  $core.List<$core.int> get commit => $_getN(0);
  @$pb.TagNumber(1)
  set commit($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasCommit() => $_has(0);
  @$pb.TagNumber(1)
  void clearCommit() => $_clearField(1);
}

class SasRevealTarget extends $pb.GeneratedMessage {
  factory SasRevealTarget({
    $core.List<$core.int>? nonce,
  }) {
    final result = SasRevealTarget._();
    if (nonce != null) result.nonce = nonce;
    return result;
  }

  SasRevealTarget._();

  factory SasRevealTarget.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      SasRevealTarget()..mergeFromBuffer(data, registry);
  factory SasRevealTarget.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      SasRevealTarget()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'SasRevealTarget',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: SasRevealTarget.$_createMessage)
    ..a<$core.List<$core.int>>(1, _omitFieldNames ? '' : 'nonce', $pb.PbFieldType.OY)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  SasRevealTarget clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  SasRevealTarget copyWith(void Function(SasRevealTarget) updates) =>
      super.copyWith((message) => updates(message as SasRevealTarget)) as SasRevealTarget;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use SasRevealTarget() / SasRevealTarget.new instead')
  static SasRevealTarget create() => SasRevealTarget._();
  static $pb.GeneratedMessage $_createMessage() => SasRevealTarget._();
  @$core.override
  SasRevealTarget createEmptyInstance() => SasRevealTarget._();
  @$core.pragma('dart2js:noInline')
  static SasRevealTarget getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<SasRevealTarget>(SasRevealTarget.$_createMessage);
  static SasRevealTarget? _defaultInstance;

  @$pb.TagNumber(1)
  $core.List<$core.int> get nonce => $_getN(0);
  @$pb.TagNumber(1)
  set nonce($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasNonce() => $_has(0);
  @$pb.TagNumber(1)
  void clearNonce() => $_clearField(1);
}

class SasRevealController extends $pb.GeneratedMessage {
  factory SasRevealController({
    $core.List<$core.int>? nonce,
  }) {
    final result = SasRevealController._();
    if (nonce != null) result.nonce = nonce;
    return result;
  }

  SasRevealController._();

  factory SasRevealController.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      SasRevealController()..mergeFromBuffer(data, registry);
  factory SasRevealController.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      SasRevealController()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'SasRevealController',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: SasRevealController.$_createMessage)
    ..a<$core.List<$core.int>>(1, _omitFieldNames ? '' : 'nonce', $pb.PbFieldType.OY)
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  SasRevealController clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  SasRevealController copyWith(void Function(SasRevealController) updates) =>
      super.copyWith((message) => updates(message as SasRevealController)) as SasRevealController;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use SasRevealController() / SasRevealController.new instead')
  static SasRevealController create() => SasRevealController._();
  static $pb.GeneratedMessage $_createMessage() => SasRevealController._();
  @$core.override
  SasRevealController createEmptyInstance() => SasRevealController._();
  @$core.pragma('dart2js:noInline')
  static SasRevealController getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<SasRevealController>(SasRevealController.$_createMessage);
  static SasRevealController? _defaultInstance;

  @$pb.TagNumber(1)
  $core.List<$core.int> get nonce => $_getN(0);
  @$pb.TagNumber(1)
  set nonce($core.List<$core.int> value) => $_setBytes(0, value);
  @$pb.TagNumber(1)
  $core.bool hasNonce() => $_has(0);
  @$pb.TagNumber(1)
  void clearNonce() => $_clearField(1);
}

class PairingConfirm extends $pb.GeneratedMessage {
  factory PairingConfirm({
    $core.bool? accepted,
    $core.String? version,
    $core.String? platform,
  }) {
    final result = PairingConfirm._();
    if (accepted != null) result.accepted = accepted;
    if (version != null) result.version = version;
    if (platform != null) result.platform = platform;
    return result;
  }

  PairingConfirm._();

  factory PairingConfirm.fromBuffer($core.List<$core.int> data,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      PairingConfirm()..mergeFromBuffer(data, registry);
  factory PairingConfirm.fromJson($core.String json,
          [$pb.ExtensionRegistry registry = $pb.ExtensionRegistry.EMPTY]) =>
      PairingConfirm()..mergeFromJson(json, registry);

  static final $pb.BuilderInfo _i = $pb.BuilderInfo(_omitMessageNames ? '' : 'PairingConfirm',
      package: const $pb.PackageName(_omitMessageNames ? '' : 'ofo.v1'),
      createEmptyInstance: PairingConfirm.$_createMessage)
    ..aOB(1, _omitFieldNames ? '' : 'accepted')
    ..aOS(2, _omitFieldNames ? '' : 'version')
    ..aOS(3, _omitFieldNames ? '' : 'platform')
    ..hasRequiredFields = false;

  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  PairingConfirm clone() => deepCopy();
  @$core.Deprecated('See https://github.com/google/protobuf.dart/issues/998.')
  PairingConfirm copyWith(void Function(PairingConfirm) updates) =>
      super.copyWith((message) => updates(message as PairingConfirm)) as PairingConfirm;

  @$core.override
  $pb.BuilderInfo get info_ => _i;

  @$core.pragma('dart2js:noInline')
  @$core.Deprecated('Use PairingConfirm() / PairingConfirm.new instead')
  static PairingConfirm create() => PairingConfirm._();
  static $pb.GeneratedMessage $_createMessage() => PairingConfirm._();
  @$core.override
  PairingConfirm createEmptyInstance() => PairingConfirm._();
  @$core.pragma('dart2js:noInline')
  static PairingConfirm getDefault() => _defaultInstance ??=
      $pb.GeneratedMessage.$_defaultFor<PairingConfirm>(PairingConfirm.$_createMessage);
  static PairingConfirm? _defaultInstance;

  @$pb.TagNumber(1)
  $core.bool get accepted => $_getBF(0);
  @$pb.TagNumber(1)
  set accepted($core.bool value) => $_setBool(0, value);
  @$pb.TagNumber(1)
  $core.bool hasAccepted() => $_has(0);
  @$pb.TagNumber(1)
  void clearAccepted() => $_clearField(1);

  @$pb.TagNumber(2)
  $core.String get version => $_getSZ(1);
  @$pb.TagNumber(2)
  set version($core.String value) => $_setString(1, value);
  @$pb.TagNumber(2)
  $core.bool hasVersion() => $_has(1);
  @$pb.TagNumber(2)
  void clearVersion() => $_clearField(2);

  @$pb.TagNumber(3)
  $core.String get platform => $_getSZ(2);
  @$pb.TagNumber(3)
  set platform($core.String value) => $_setString(2, value);
  @$pb.TagNumber(3)
  $core.bool hasPlatform() => $_has(2);
  @$pb.TagNumber(3)
  void clearPlatform() => $_clearField(3);
}

const $core.bool _omitFieldNames = $core.bool.fromEnvironment('protobuf.omit_field_names');
const $core.bool _omitMessageNames = $core.bool.fromEnvironment('protobuf.omit_message_names');
