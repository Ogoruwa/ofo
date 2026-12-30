import "package:flutter/material.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";
import "package:go_router/go_router.dart";
import "package:ofo_ozi/models/node.model.dart";
import "package:ofo_ozi/providers/node.provider.dart";
import "package:ofo_ozi/providers/profile.provider.dart";
import "package:ofo_ozi/providers/userconfig.provider.dart";
import "package:ofo_ozi/routes.dart";
import "package:ofo_ozi/utilities/app_feedback.dart";
import "package:ofo_ozi/utilities/app_logger.dart";
import "package:ofo_ozi/widgets/app_primitives.dart";

enum NodeRoleSelection {
  controller(
    label: "Controller only",
    description: "Send commands to paired Peers without opening listening ports or broadcasting.",
    nodeMode: NodeMode.controller,
  ),
  target(
    label: "Target only",
    description: "Accept authorized commands from paired Controllers.",
    nodeMode: NodeMode.target,
  ),
  dual(
    label: "Dual",
    description: "Act as both Controller and Target on this Node.",
    nodeMode: NodeMode.dual,
  );

  final String label;
  final String description;
  final NodeMode nodeMode;

  const NodeRoleSelection({required this.label, required this.description, required this.nodeMode});
}

class OnboardingNodeModeNotifier extends Notifier<NodeRoleSelection> {
  @override
  NodeRoleSelection build() => NodeRoleSelection.controller;

  void select(NodeRoleSelection role) => state = role;
}

final onboardingNodeModeProvider = NotifierProvider<OnboardingNodeModeNotifier, NodeRoleSelection>(
  OnboardingNodeModeNotifier.new,
);

class OnboardingRoute extends ConsumerStatefulWidget {
  const OnboardingRoute({super.key});

  @override
  ConsumerState<OnboardingRoute> createState() => _OnboardingRouteState();
}

class _OnboardingRouteState extends ConsumerState<OnboardingRoute> {
  final _pageController = PageController();
  int _pageIndex = 0;
  bool _initializing = false;

  static const _totalPages = 3;

  @override
  void dispose() {
    _pageController.dispose();
    super.dispose();
  }

  void _next() {
    if (_pageIndex < _totalPages - 1) {
      _pageController.nextPage(
        duration: const Duration(milliseconds: 220),
        curve: Curves.easeOutCubic,
      );
    }
  }

  Future<void> _complete({required bool pairNow}) async {
    if (_initializing) return;
    setState(() => _initializing = true);

    try {
      final nodeMode = ref.read(onboardingNodeModeProvider).nodeMode;
      final nodeNotifier = ref.read(UserConfigProviders.node.notifier);
      final nodeStatusNotifier = ref.read(nodeStatusProvider.notifier);
      final activeProfileNotifier = ref.read(activeProfileProvider.notifier);
      final metricsNotifier = ref.read(UserConfigProviders.metrics.notifier);

      await nodeNotifier.setNodeMode(nodeMode);
      await nodeStatusNotifier.start(mode: nodeMode);
      if (!mounted) return;
      if (ref.read(nodeStatusProvider).controllerRole) {
        await activeProfileNotifier.ensureDefaultProfile();
      }
      await metricsNotifier.completeOnboarding();

      if (!mounted) return;
      context.goNamed(AppRoutes.home.name);
      if (pairNow) {
        context.pushNamed(AppRoutes.peers.name);
      }
    } catch (error, stack) {
      AppLogger.error("onboarding.complete", error, stack);
      if (!mounted) return;
      AppFeedback.showError(context, "Could not initialize Ọfọ: $error");
    } finally {
      if (mounted) {
        setState(() => _initializing = false);
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final muted = cs.onSurface.withValues(alpha: 0.65);
    final selectedRole = ref.watch(onboardingNodeModeProvider);

    return AppPageScaffold(
      title: "",
      showAppBar: false,
      padding: const EdgeInsets.fromLTRB(24, 24, 24, 20),
      body: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          // Subtle step indicator
          Row(
            children: [
              for (var i = 0; i < _totalPages; i++) ...[
                if (i > 0) const SizedBox(width: 6),
                AnimatedContainer(
                  duration: const Duration(milliseconds: 180),
                  height: 3,
                  width: i == _pageIndex ? 28 : 12,
                  decoration: BoxDecoration(
                    borderRadius: BorderRadius.circular(2),
                    color: i <= _pageIndex ? cs.primary : cs.outline,
                  ),
                ),
              ],
              const Spacer(),
              if (_pageIndex < _totalPages - 1)
                TextButton(
                  key: const Key("onboarding_skip_button"),
                  onPressed: _initializing ? null : () => _complete(pairNow: false),
                  child: _initializing
                      ? const SizedBox(
                          width: 16,
                          height: 16,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        )
                      : const Text("Skip"),
                ),
            ],
          ),
          const SizedBox(height: 24),

          // Pages
          Expanded(
            child: PageView(
              controller: _pageController,
              physics: const ClampingScrollPhysics(),
              onPageChanged: (index) => setState(() => _pageIndex = index),
              children: [
                // Step 1: Local-first principle
                _OnboardingStep(
                  icon: Icons.shield_outlined,
                  title: "Local authority, no cloud",
                  body: "Ọfọ runs on your local network and discards audio immediately after inference.",
                  footer: Text(
                    "Pairing grants zero permissions by default.",
                    style: theme.textTheme.bodySmall?.copyWith(color: muted),
                  ),
                ),

                // Step 2: Node role selection
                Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  mainAxisAlignment: MainAxisAlignment.center,
                  children: [
                    Icon(Icons.hub_outlined, size: 32, color: cs.primary),
                    const SizedBox(height: 16),
                    Text(
                      "Choose this Node's role",
                      style: theme.textTheme.headlineSmall?.copyWith(fontWeight: FontWeight.w600),
                    ),
                    const SizedBox(height: 8),
                    Text(
                      "Each OS user gets a cryptographic Node identity secured by device storage.",
                      style: theme.textTheme.bodyMedium?.copyWith(color: muted),
                    ),
                    const SizedBox(height: 20),
                    for (final role in NodeRoleSelection.values) ...[
                      _RoleOptionCard(
                        role: role,
                        selected: selectedRole == role,
                        onTap: () => ref.read(onboardingNodeModeProvider.notifier).select(role),
                      ),
                      const SizedBox(height: 12),
                    ],
                  ],
                ),

                // Step 3: Ready
                _OnboardingStep(
                  icon: Icons.qr_code_scanner_rounded,
                  title: "Ready to pair a Peer",
                  body: "Pair another local Node using a 90-second QR or SAS window when you are ready.",
                  footer: Text(
                    "Node role: ${selectedRole.label}",
                    style: theme.textTheme.labelMedium?.copyWith(color: muted),
                  ),
                ),
              ],
            ),
          ),

          const SizedBox(height: 16),

          // Bottom actions
          if (_pageIndex < _totalPages - 1)
            ElevatedButton(onPressed: _next, child: const Text("Continue"))
          else ...[
            ElevatedButton(
              onPressed: _initializing ? null : () => _complete(pairNow: true),
              child: _initializing
                  ? const SizedBox(
                      width: 18,
                      height: 18,
                      child: CircularProgressIndicator(strokeWidth: 2),
                    )
                  : const Text("Initialize & pair a Peer"),
            ),
            const SizedBox(height: 10),
            OutlinedButton(
              onPressed: _initializing ? null : () => _complete(pairNow: false),
              child: const Text("Go to Home"),
            ),
          ],
        ],
      ),
    );
  }
}

class _OnboardingStep extends StatelessWidget {
  final IconData icon;
  final String title;
  final String body;
  final Widget? footer;

  const _OnboardingStep({required this.icon, required this.title, required this.body, this.footer});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final muted = cs.onSurface.withValues(alpha: 0.72);

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      mainAxisAlignment: MainAxisAlignment.center,
      children: [
        Icon(icon, size: 36, color: cs.primary),
        const SizedBox(height: 20),
        Text(title, style: theme.textTheme.headlineSmall?.copyWith(fontWeight: FontWeight.w600)),
        const SizedBox(height: 12),
        Text(body, style: theme.textTheme.bodyMedium?.copyWith(color: muted, height: 1.45)),
        if (footer != null) ...[const SizedBox(height: 16), footer!],
      ],
    );
  }
}

class _RoleOptionCard extends StatelessWidget {
  final NodeRoleSelection role;
  final bool selected;
  final VoidCallback onTap;

  const _RoleOptionCard({required this.role, required this.selected, required this.onTap});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final muted = cs.onSurface.withValues(alpha: 0.65);

    return Material(
      color: cs.surfaceContainer,
      borderRadius: BorderRadius.circular(14),
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(14),
        child: Container(
          padding: const EdgeInsets.all(16),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(14),
            border: Border.all(
              color: selected ? cs.primary : cs.outline,
              width: selected ? 1.5 : 1,
            ),
          ),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(
                selected
                    ? Icons.radio_button_checked_rounded
                    : Icons.radio_button_unchecked_rounded,
                size: 20,
                color: selected ? cs.primary : muted,
              ),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      role.label,
                      style: theme.textTheme.titleSmall?.copyWith(fontWeight: FontWeight.w600),
                    ),
                    const SizedBox(height: 4),
                    Text(
                      role.description,
                      style: theme.textTheme.bodySmall?.copyWith(color: muted, height: 1.35),
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
