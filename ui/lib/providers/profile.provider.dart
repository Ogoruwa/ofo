import "dart:async";

import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/generated/bridge/api.dart";
import "package:ofo_ozi/models/profile.model.dart";
import "package:ofo_ozi/providers/bridge.provider.dart";
import "package:ofo_ozi/providers/node.provider.dart";

ProfileRole _parseProfileRole(String raw) {
  return switch (raw.toLowerCase()) {
    "owner" => ProfileRole.owner,
    "guest" => ProfileRole.guest,
    _ => ProfileRole.member,
  };
}

Profile _profileFromDto(ProfileDto dto) {
  return Profile(id: dto.id, name: dto.name, role: _parseProfileRole(dto.role));
}

class ProfilesNotifier extends AsyncNotifier<List<Profile>> {
  @override
  Future<List<Profile>> build() async {
    final (running, controllerRole) = ref.watch(
      nodeStatusProvider.select((s) => (s.running, s.controllerRole)),
    );
    if (!running || !controllerRole) {
      return const [];
    }
    return _loadProfilesFromLocalNode();
  }

  Future<List<Profile>> _loadProfilesFromLocalNode() async {
    final status = ref.read(nodeStatusProvider);
    if (!status.running || !status.controllerRole) {
      return const [];
    }
    final dtos = await ref.read(ofoBridgeProvider).listProfiles();
    return dtos.map(_profileFromDto).toList(growable: false);
  }

  Future<void> refresh() async {
    state = const AsyncLoading();
    state = await AsyncValue.guard(_loadProfilesFromLocalNode);
  }

  Future<void> updateProfile(Profile updatedProfile) async {
    final current = state.value ?? const [];
    state = const AsyncLoading();
    state = await AsyncValue.guard(() async {
      final dto = await ref
          .read(ofoBridgeProvider)
          .upsertProfile(
            id: updatedProfile.id,
            name: updatedProfile.name,
            role: updatedProfile.role.name,
          );
      final saved = _profileFromDto(dto);
      final found = current.any((p) => p.id == saved.id);
      return found ? [for (final p in current) p.id == saved.id ? saved : p] : [...current, saved];
    });
  }

  void recordProfile(Profile saved) {
    final current = state.value ?? const [];
    final found = current.any((p) => p.id == saved.id);
    state = AsyncData(
      found ? [for (final p in current) p.id == saved.id ? saved : p] : [...current, saved],
    );
  }

  Future<void> deleteProfile(String id) async {
    state = const AsyncLoading();
    state = await AsyncValue.guard(() async {
      final dtos = await ref.read(ofoBridgeProvider).deleteProfile(id: id);
      return dtos.map(_profileFromDto).toList(growable: false);
    });
  }
}

final profileByIdProvider = Provider.autoDispose.family<AsyncValue<Profile?>, String>((
  ref,
  profileId,
) {
  return ref
      .watch(profilesProvider)
      .whenData((profiles) => profiles.where((p) => p.id == profileId).firstOrNull);
});

class ActiveProfileNotifier extends AsyncNotifier<Profile> {
  @override
  Future<Profile> build() async {
    final (running, controllerRole, statusActiveId) = ref.watch(
      nodeStatusProvider.select((s) => (s.running, s.controllerRole, s.activeProfileId)),
    );
    if (!running || !controllerRole) {
      return _defaultProfile();
    }
    final profiles = await ref.watch(profilesProvider.future);
    if (profiles.isEmpty) {
      return _createAndSelectDefault();
    }
    return (statusActiveId != null
            ? profiles.where((p) => p.id == statusActiveId).firstOrNull
            : null) ??
        profiles.first;
  }

  Future<void> selectProfile(Profile profile) async {
    final bridge = ref.read(ofoBridgeProvider);
    if (profile.role == ProfileRole.owner && state.value?.role != ProfileRole.owner) {
      await bridge.localAuthBegin();
    }
    final dto = await bridge.selectProfile(id: profile.id);
    state = AsyncData(_profileFromDto(dto));
  }

  Future<void> ensureDefaultProfile() async {
    final profiles = await ref.read(profilesProvider.future);
    if (profiles.isNotEmpty) {
      final active = profiles.first;
      if (state.value == null) {
        state = AsyncData(active);
      }
      return;
    }

    final saved = await _createAndSelectDefault();
    state = AsyncData(saved);
  }

  Future<Profile> _createAndSelectDefault() async {
    final fallback = _defaultProfile();
    final bridge = ref.read(ofoBridgeProvider);
    final dto = await bridge.upsertProfile(
      id: fallback.id,
      name: fallback.name,
      role: fallback.role.name,
    );
    await bridge.selectProfile(id: dto.id);
    final saved = _profileFromDto(dto);
    Future.microtask(() {
      if (ref.mounted) {
        ref.read(profilesProvider.notifier).recordProfile(saved);
      }
    });
    return saved;
  }

  Profile _defaultProfile() =>
      const Profile(id: "default", name: "Default", role: ProfileRole.owner);
}

final profilesProvider = AsyncNotifierProvider<ProfilesNotifier, List<Profile>>(
  ProfilesNotifier.new,
);

final activeProfileProvider = AsyncNotifierProvider<ActiveProfileNotifier, Profile>(
  ActiveProfileNotifier.new,
);
