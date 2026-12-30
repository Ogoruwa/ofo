import "package:flutter/material.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";
import "package:go_router/go_router.dart";

import "package:ofo_ozi/models/profile.model.dart";
import "package:ofo_ozi/providers/profile.provider.dart";
import "package:ofo_ozi/theme/theme.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";

class ProfileRoute extends ConsumerStatefulWidget {
  final String? profileId;
  final bool initiallyEditing;

  const ProfileRoute({super.key, this.profileId, this.initiallyEditing = false});

  @override
  ConsumerState<ProfileRoute> createState() => _ProfileRouteState();
}

class _ProfileRouteState extends ConsumerState<ProfileRoute> {
  final _formKey = GlobalKey<FormState>();
  final _nameController = TextEditingController();

  late bool _isEditing;
  ProfileRole _selectedRole = ProfileRole.member;
  bool _hydrated = false;
  bool _saving = false;

  bool get _isNewProfile => widget.profileId == null;

  @override
  void initState() {
    super.initState();
    _isEditing = _isNewProfile || widget.initiallyEditing;
    _tryHydrateSynchronously();
  }

  @override
  void didUpdateWidget(covariant ProfileRoute oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.profileId != widget.profileId) {
      _hydrated = false;
      _isEditing = _isNewProfile || widget.initiallyEditing;
      _nameController.clear();
      _selectedRole = ProfileRole.member;
      _tryHydrateSynchronously();
    }
  }

  @override
  void dispose() {
    _nameController.dispose();
    super.dispose();
  }

  void _tryHydrateSynchronously() {
    final id = widget.profileId;
    if (id == null) return;
    final initial = ref.read(profileByIdProvider(id)).unwrapPrevious().value;
    if (initial != null) {
      _hydrateFrom(initial);
    }
  }

  void _hydrateFrom(Profile profile) {
    _nameController.text = profile.name;
    _selectedRole = profile.role;
    _hydrated = true;
  }

  void _toggleEditMode(Profile profile) {
    if (_saving) return;
    setState(() {
      _hydrateFrom(profile);
      _isEditing = !_isEditing;
    });
  }

  Future<void> _save(Profile? existingProfile) async {
    if (_saving) return;
    if (!(_formKey.currentState?.validate() ?? false)) return;

    final name = _nameController.text.trim();
    setState(() => _saving = true);
    try {
      final updated = existingProfile == null
          ? Profile(
              id: "profile-${DateTime.now().millisecondsSinceEpoch}",
              name: name,
              role: _selectedRole,
            )
          : existingProfile.copyWith(name: name, role: _selectedRole);

      if (existingProfile != null) {
        await ref.read(profilesProvider.notifier).updateProfile(updated);
      }
      if (!mounted) return;

      if (_isNewProfile) {
        if (context.canPop()) {
          context.pop(updated);
        }
      } else {
        setState(() => _isEditing = false);
      }
    } finally {
      if (mounted) {
        setState(() => _saving = false);
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final id = widget.profileId;

    if (id == null) {
      return _buildScaffold(context, existing: null);
    }

    ref.listen<AsyncValue<Profile?>>(profileByIdProvider(id), (_, next) {
      final loaded = next.unwrapPrevious().value;
      if (!_hydrated && loaded != null) {
        setState(() => _hydrateFrom(loaded));
      }
    });

    final profileAsync = ref.watch(profileByIdProvider(id));

    return profileAsync.when(
      loading: () => const AppPageScaffold(
        title: "Profile",
        body: Center(child: CircularProgressIndicator()),
      ),
      error: (_, _) => AppPageScaffold(
        title: "Profile",
        body: _ProfileMessageState(
          icon: Icons.error_outline_rounded,
          title: "Could not load profile",
          body: "Local profile storage did not respond.",
          actionLabel: "Retry",
          onAction: () => ref.invalidate(profileByIdProvider(id)),
        ),
      ),
      data: (profile) {
        if (profile == null) {
          return AppPageScaffold(
            title: "Profile",
            body: _ProfileMessageState(
              icon: Icons.person_off_outlined,
              title: "Profile not found",
              body: "This local controller profile no longer exists.",
              actionLabel: "Go back",
              onAction: () {
                if (context.canPop()) context.pop();
              },
            ),
          );
        }
        return _buildScaffold(context, existing: profile);
      },
    );
  }

  Widget _buildScaffold(BuildContext context, {required Profile? existing}) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;

    final activeRole = _isEditing ? _selectedRole : (existing?.role ?? ProfileRole.member);
    final displayName = _isEditing
        ? (_nameController.text.trim().isEmpty ? "Unnamed profile" : _nameController.text.trim())
        : (existing?.name ?? "Unnamed profile");

    final title = _isNewProfile
        ? "New profile"
        : _isEditing
        ? "Edit profile"
        : "Profile";

    return AppPageScaffold(
      title: title,
      actions: [
        if (existing != null)
          IconButton(
            icon: Icon(_isEditing ? Icons.visibility_outlined : Icons.edit_outlined),
            tooltip: _isEditing ? "View mode" : "Edit mode",
            onPressed: () => _toggleEditMode(existing),
          ),
      ],
      body: Form(
        key: _formKey,
        child: ListView(
          physics: const ClampingScrollPhysics(),
          padding: EdgeInsets.zero,
          children: [
            AppSurfaceCard(
              padding: const EdgeInsets.all(AppThemeSpacing.md),
              child: Row(
                children: [
                  Container(
                    width: 44,
                    height: 44,
                    decoration: BoxDecoration(
                      color: scheme.surfaceContainerLow,
                      borderRadius: const BorderRadius.all(Radius.circular(10)),
                      border: Border.all(color: scheme.outlineVariant),
                    ),
                    child: Icon(
                      activeRole.isAdmin
                          ? Icons.verified_user_outlined
                          : Icons.person_outline_rounded,
                      color: activeRole == ProfileRole.owner ? scheme.secondary : scheme.primary,
                    ),
                  ),
                  const SizedBox(width: AppThemeSpacing.sm),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          displayName,
                          style: theme.textTheme.titleMedium?.copyWith(fontWeight: FontWeight.w600),
                          overflow: TextOverflow.ellipsis,
                        ),
                        const SizedBox(height: 2),
                        Text(
                          existing?.id ?? "Local controller profile",
                          style: theme.textTheme.bodySmall?.copyWith(
                            color: scheme.onSurfaceVariant,
                          ),
                        ),
                      ],
                    ),
                  ),
                  _ModeBadge(isEditing: _isEditing),
                ],
              ),
            ),
            const SizedBox(height: AppThemeSpacing.lg),
            const AppSectionLabel("Name"),
            const SizedBox(height: AppThemeSpacing.xs),
            if (_isEditing)
              TextFormField(
                controller: _nameController,
                textInputAction: TextInputAction.done,
                onChanged: (_) => setState(() {}),
                validator: (value) {
                  if (value == null || value.trim().isEmpty) {
                    return "Enter a profile name.";
                  }
                  return null;
                },
                decoration: const InputDecoration(hintText: "e.g. Primary, Studio, Guest"),
              )
            else
              _ReadOnlyField(value: existing?.name ?? ""),
            const SizedBox(height: AppThemeSpacing.lg),
            const AppSectionLabel("Authority role"),
            const SizedBox(height: AppThemeSpacing.xs),
            if (_isEditing)
              for (final role in ProfileRole.values) ...[
                _RoleOptionTile(
                  role: role,
                  selected: _selectedRole == role,
                  onTap: () => setState(() => _selectedRole = role),
                ),
                const SizedBox(height: AppThemeSpacing.sm),
              ]
            else
              _ReadOnlyField(value: activeRole.label, subtitle: _roleSummary(activeRole)),
            const SizedBox(height: AppThemeSpacing.xl),
            if (_isEditing) ...[
              ElevatedButton(
                onPressed: _saving ? null : () => _save(existing),
                child: _saving
                    ? const SizedBox(
                        width: 18,
                        height: 18,
                        child: CircularProgressIndicator(strokeWidth: 2),
                      )
                    : Text(_isNewProfile ? "Create profile" : "Save changes"),
              ),
              if (existing != null) ...[
                const SizedBox(height: AppThemeSpacing.xs),
                OutlinedButton(
                  onPressed: _saving ? null : () => _toggleEditMode(existing),
                  child: const Text("Cancel"),
                ),
              ],
            ] else if (existing != null)
              OutlinedButton.icon(
                onPressed: () => _toggleEditMode(existing),
                icon: const Icon(Icons.edit_outlined, size: 18),
                label: const Text("Edit profile"),
              ),
          ],
        ),
      ),
    );
  }

  String _roleSummary(ProfileRole role) => switch (role) {
    ProfileRole.owner => "Full local authority; selecting Owner requires OS step-up.",
    ProfileRole.member => "Standard device commands.",
    ProfileRole.guest => "Restricted capability ceiling.",
  };
}

class _ProfileMessageState extends StatelessWidget {
  final IconData icon;
  final String title;
  final String body;
  final String actionLabel;
  final VoidCallback onAction;

  const _ProfileMessageState({
    required this.icon,
    required this.title,
    required this.body,
    required this.actionLabel,
    required this.onAction,
  });

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;

    return Center(
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: AppThemeSpacing.xl),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(icon, size: 36, color: scheme.onSurfaceVariant),
            const SizedBox(height: AppThemeSpacing.sm),
            Text(title, style: theme.textTheme.titleSmall?.copyWith(fontWeight: FontWeight.w600)),
            const SizedBox(height: AppThemeSpacing.xxs),
            Text(
              body,
              style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
              textAlign: TextAlign.center,
            ),
            const SizedBox(height: AppThemeSpacing.lg),
            OutlinedButton(onPressed: onAction, child: Text(actionLabel)),
          ],
        ),
      ),
    );
  }
}

class _ModeBadge extends StatelessWidget {
  final bool isEditing;

  const _ModeBadge({required this.isEditing});

  @override
  Widget build(BuildContext context) {
    return AppStatusPill(
      label: isEditing ? "Edit" : "View",
      tone: isEditing ? AppTone.cool : AppTone.neutral,
      icon: isEditing ? Icons.edit_outlined : Icons.visibility_outlined,
    );
  }
}

class _ReadOnlyField extends StatelessWidget {
  final String value;
  final String? subtitle;

  const _ReadOnlyField({required this.value, this.subtitle});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;

    return AppSurfaceCard(
      padding: const EdgeInsets.all(AppThemeSpacing.sm),
      color: scheme.surfaceContainerLow,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(value, style: theme.textTheme.bodyLarge?.copyWith(fontWeight: FontWeight.w500)),
          if (subtitle != null) ...[
            const SizedBox(height: 4),
            Text(
              subtitle!,
              style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
            ),
          ],
        ],
      ),
    );
  }
}

class _RoleOptionTile extends StatelessWidget {
  final ProfileRole role;
  final bool selected;
  final VoidCallback onTap;

  const _RoleOptionTile({required this.role, required this.selected, required this.onTap});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final accent = role == ProfileRole.owner ? scheme.secondary : scheme.primary;

    final subtitle = switch (role) {
      ProfileRole.owner => "Full local authority; requires OS step-up to elevate.",
      ProfileRole.member => "Standard device commands.",
      ProfileRole.guest => "Restricted capability ceiling.",
    };

    return AppSurfaceCard(
      onTap: onTap,
      color: selected ? Color.lerp(scheme.surface, accent, 0.08) : scheme.surface,
      borderColor: selected ? accent : scheme.outlineVariant,
      padding: const EdgeInsets.all(AppThemeSpacing.sm),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Icon(
            selected ? Icons.radio_button_checked_rounded : Icons.radio_button_unchecked_rounded,
            size: 20,
            color: selected ? accent : scheme.onSurfaceVariant,
          ),
          const SizedBox(width: AppThemeSpacing.sm),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    Text(
                      role.label,
                      style: theme.textTheme.titleSmall?.copyWith(fontWeight: FontWeight.w600),
                    ),
                    if (role == ProfileRole.owner) ...[
                      const SizedBox(width: AppThemeSpacing.xs),
                      const AppStatusPill(
                        label: "OS step-up",
                        tone: AppTone.amber,
                        icon: Icons.lock_outline_rounded,
                      ),
                    ],
                  ],
                ),
                const SizedBox(height: 2),
                Text(
                  subtitle,
                  style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}
