import "package:flutter/material.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";
import "package:go_router/go_router.dart";

import "package:ofo_ozi/routes.dart";
import "package:ofo_ozi/models/profile.model.dart";
import "package:ofo_ozi/providers/profile.provider.dart";
import "package:ofo_ozi/theme/theme.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";

class ProfilesRoute extends ConsumerWidget {
  const ProfilesRoute({super.key});

  void _openNewProfile(BuildContext context) {
    context.pushNamed(AppRoutes.profileCreation.name);
  }

  void _openProfile(BuildContext context, Profile profile) {
    context.pushNamed(AppRoutes.profile.name, pathParameters: {"profileId": profile.id});
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final profilesAsync = ref.watch(profilesProvider);
    final activeProfileId = ref.watch(activeProfileProvider).value?.id;

    return AppPageScaffold(
      title: "Profiles",
      actions: [
        IconButton(
          icon: const Icon(Icons.refresh_rounded),
          tooltip: "Refresh profiles",
          onPressed: () => ref.read(profilesProvider.notifier).refresh(),
        ),
      ],
      body: profilesAsync.when(
        loading: () => const Center(child: CircularProgressIndicator()),
        error: (error, _) =>
            _ProfilesErrorState(onRetry: () => ref.read(profilesProvider.notifier).refresh()),
        data: (profiles) {
          if (profiles.isEmpty) {
            return _EmptyProfilesState(onAddTap: () => _openNewProfile(context));
          }

          return ListView.separated(
            physics: const ClampingScrollPhysics(),
            padding: const EdgeInsets.only(bottom: 96),
            itemCount: profiles.length,
            separatorBuilder: (_, _) => const SizedBox(height: AppThemeSpacing.sm),
            itemBuilder: (context, index) {
              final profile = profiles[index];
              return _ProfileCard(
                profile: profile,
                isActive: profile.id == activeProfileId,
                onTap: () => _openProfile(context, profile),
              );
            },
          );
        },
      ),
    );
  }
}

class _ProfileCard extends StatelessWidget {
  final Profile profile;
  final bool isActive;
  final VoidCallback onTap;

  const _ProfileCard({required this.profile, required this.isActive, required this.onTap});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final accent = profile.role == ProfileRole.owner ? scheme.secondary : scheme.primary;

    return AppSurfaceCard(
      onTap: onTap,
      borderColor: isActive ? scheme.primary : scheme.outlineVariant,
      padding: const EdgeInsets.all(AppThemeSpacing.md),
      semanticLabel: "${profile.name}. ${profile.role.label}.",
      child: Row(
        children: [
          Container(
            width: 40,
            height: 40,
            decoration: BoxDecoration(
              color: scheme.surfaceContainerLow,
              borderRadius: const BorderRadius.all(Radius.circular(10)),
              border: Border.all(color: scheme.outlineVariant),
            ),
            child: Icon(
              profile.role.isAdmin ? Icons.verified_user_outlined : Icons.person_outline_rounded,
              size: 20,
              color: isActive ? scheme.primary : accent,
            ),
          ),
          const SizedBox(width: AppThemeSpacing.sm),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    Flexible(
                      child: Text(
                        profile.name,
                        style: theme.textTheme.titleSmall?.copyWith(fontWeight: FontWeight.w600),
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                    if (isActive) ...[
                      const SizedBox(width: AppThemeSpacing.xs),
                      const AppStatusPill(
                        label: "Active",
                        tone: AppTone.cool,
                        icon: Icons.check_rounded,
                      ),
                    ],
                  ],
                ),
                const SizedBox(height: 4),
                Row(
                  children: [
                    Text(
                      profile.role.label,
                      style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
                    ),
                    if (profile.role == ProfileRole.owner) ...[
                      const SizedBox(width: AppThemeSpacing.xs),
                      const AppStatusPill(
                        label: "OS step-up",
                        tone: AppTone.amber,
                        icon: Icons.lock_outline_rounded,
                      ),
                    ],
                  ],
                ),
              ],
            ),
          ),
          Icon(Icons.chevron_right_rounded, size: 20, color: scheme.onSurfaceVariant),
        ],
      ),
    );
  }
}

class _EmptyProfilesState extends StatelessWidget {
  final VoidCallback onAddTap;

  const _EmptyProfilesState({required this.onAddTap});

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
            Icon(Icons.person_off_outlined, size: 36, color: scheme.onSurfaceVariant),
            const SizedBox(height: AppThemeSpacing.sm),
            Text(
              "No controller profiles",
              style: theme.textTheme.titleSmall?.copyWith(fontWeight: FontWeight.w600),
            ),
            const SizedBox(height: AppThemeSpacing.xxs),
            Text(
              "Add a local profile to manage roles on this Device.",
              style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
              textAlign: TextAlign.center,
            ),
            const SizedBox(height: AppThemeSpacing.lg),
            ElevatedButton.icon(
              onPressed: onAddTap,
              icon: const Icon(Icons.add_rounded, size: 18),
              label: const Text("Add profile"),
            ),
          ],
        ),
      ),
    );
  }
}

class _ProfilesErrorState extends StatelessWidget {
  final VoidCallback onRetry;

  const _ProfilesErrorState({required this.onRetry});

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
            Icon(Icons.error_outline_rounded, size: 36, color: scheme.onSurfaceVariant),
            const SizedBox(height: AppThemeSpacing.sm),
            Text(
              "Could not load profiles",
              style: theme.textTheme.titleSmall?.copyWith(fontWeight: FontWeight.w600),
            ),
            const SizedBox(height: AppThemeSpacing.xxs),
            Text(
              "Local profile storage did not respond.",
              style: theme.textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
              textAlign: TextAlign.center,
            ),
            const SizedBox(height: AppThemeSpacing.lg),
            OutlinedButton(onPressed: onRetry, child: const Text("Retry")),
          ],
        ),
      ),
    );
  }
}
