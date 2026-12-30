import "package:flutter/material.dart";
import "package:go_router/go_router.dart";
import "package:flutter_riverpod/flutter_riverpod.dart";

import "package:ofo_ozi/routes/home.route.dart";
import "package:ofo_ozi/routes/audit.route.dart";
import "package:ofo_ozi/routes/peers.route.dart";
import "package:ofo_ozi/routes/profile.route.dart";
import "package:ofo_ozi/routes/storage.route.dart";
import "package:ofo_ozi/routes/display.route.dart";
import "package:ofo_ozi/routes/settings.route.dart";
import "package:ofo_ozi/routes/security.route.dart";
import "package:ofo_ozi/routes/profiles.route.dart";
import "package:ofo_ozi/routes/mini_hud.route.dart";
import "package:ofo_ozi/routes/authority.route.dart";
import "package:ofo_ozi/routes/onboarding.route.dart";
import "package:ofo_ozi/routes/diagnostics.route.dart";
import "package:ofo_ozi/routes/node_settings.route.dart";
import "package:ofo_ozi/routes/quick_actions.route.dart";
import "package:ofo_ozi/providers/userconfig.provider.dart";
import "package:ofo_ozi/routes/advanced_settings.route.dart";
import "package:ofo_ozi/routes/notification_settings.route.dart";

enum AppRoutes {
  root(null, "/"),

  // Auth
  onboarding(AppRoutes.root, "onboarding"),

  // Shell
  home(AppRoutes.root, "home"),
  peers(AppRoutes.root, "peers"),
  audit(AppRoutes.root, "audit"),
  authority(AppRoutes.root, "authority"),
  quickActions(AppRoutes.root, "quick-actions"),
  miniHud(AppRoutes.root, "mini-hud"),
  settings(AppRoutes.root, "settings"),

  // Profile
  profiles(AppRoutes.root, "profiles"),
  profile(AppRoutes.profiles, "profile"),
  profileCreation(AppRoutes.profiles, "profile-creation"),
  profileEdit(AppRoutes.profiles, "profile-edit"),

  // Settings
  nodeSettings(AppRoutes.settings, "node-settings"),
  advancedSettings(AppRoutes.settings, "developer-settings"),
  security(AppRoutes.settings, "security"),
  displaySettings(AppRoutes.settings, "display"),
  notificationSettings(AppRoutes.settings, "notifications"),
  diagnostics(AppRoutes.settings, "diagnostics"),
  storage(AppRoutes.settings, "storage"),
  controllerSettings(AppRoutes.settings, "controller"),
  targetSettings(AppRoutes.settings, "target");

  final String name;
  final AppRoutes? parent;

  const AppRoutes(this.parent, this.name);

  String get path =>
      parent == null ? name : (parent!.path == "/" ? "/$name" : "${parent!.path}/$name");
}

const pushedRouteSuffix = "_pushed";
final GlobalKey<NavigatorState> _rootNavigatorKey = GlobalKey<NavigatorState>();

final initialRouteProvider = FutureProvider<AppRoutes>((ref) async {
  final metrics = await ref.read(
    UserConfigProviders.metrics.selectAsync((metrics) => (isOnboarded: metrics.isOnboarded)),
  );
  return metrics.isOnboarded ? AppRoutes.home : AppRoutes.onboarding;
});

final appRouterProvider = FutureProvider<GoRouter>((ref) async {
  final initialRoute = await ref.read(initialRouteProvider.future);

  return GoRouter(
    initialLocation: initialRoute.path,
    navigatorKey: _rootNavigatorKey,
    restorationScopeId: "router",
    routes: [
      GoRoute(
        path: AppRoutes.root.name,
        name: AppRoutes.root.name,
        redirect: (context, state) => state.uri.path == "/" ? AppRoutes.home.path : null,
        routes: [
          GoRoute(
            name: AppRoutes.onboarding.name,
            path: AppRoutes.onboarding.name,
            builder: (_, _) => const OnboardingRoute(),
          ),

          GoRoute(
            name: AppRoutes.home.name,
            path: AppRoutes.home.name,
            builder: (context, state) =>
                HomeRoute(initialCommand: state.uri.queryParameters["cmd"]),
          ),
          GoRoute(
            name: AppRoutes.settings.name,
            path: AppRoutes.settings.name,
            parentNavigatorKey: _rootNavigatorKey,
            builder: (context, state) => const SettingsRoute(),
            routes: [
              GoRoute(
                name: AppRoutes.nodeSettings.name,
                path: AppRoutes.nodeSettings.name,
                parentNavigatorKey: _rootNavigatorKey,
                builder: (context, state) => const NodeSettingsRoute(),
              ),
              GoRoute(
                name: AppRoutes.advancedSettings.name,
                path: AppRoutes.advancedSettings.name,
                parentNavigatorKey: _rootNavigatorKey,
                builder: (context, state) => const AdvancedSettingsRoute(),
              ),
              GoRoute(
                name: AppRoutes.security.name,
                path: AppRoutes.security.name,
                parentNavigatorKey: _rootNavigatorKey,
                builder: (context, state) => const SecurityRoute(),
              ),
              GoRoute(
                name: AppRoutes.displaySettings.name,
                path: AppRoutes.displaySettings.name,
                parentNavigatorKey: _rootNavigatorKey,
                builder: (context, state) => const DisplaySettingsRoute(),
              ),
              GoRoute(
                name: AppRoutes.notificationSettings.name,
                path: AppRoutes.notificationSettings.name,
                parentNavigatorKey: _rootNavigatorKey,
                builder: (context, state) => const NotificationSettingsRoute(),
              ),
              GoRoute(
                name: AppRoutes.diagnostics.name,
                path: AppRoutes.diagnostics.name,
                parentNavigatorKey: _rootNavigatorKey,
                builder: (context, state) => const DiagnosticsRoute(),
              ),
              GoRoute(
                name: AppRoutes.storage.name,
                path: AppRoutes.storage.name,
                parentNavigatorKey: _rootNavigatorKey,
                builder: (context, state) => const StorageRoute(),
              ),
            ],
          ),

          GoRoute(
            name: AppRoutes.peers.name,
            path: AppRoutes.peers.name,
            parentNavigatorKey: _rootNavigatorKey,
            builder: (context, state) =>
                PeersRoute(initialPeerId: state.uri.queryParameters["peer"]),
          ),
          GoRoute(
            name: AppRoutes.audit.name,
            path: AppRoutes.audit.name,
            parentNavigatorKey: _rootNavigatorKey,
            builder: (context, state) => const AuditRoute(),
          ),
          GoRoute(
            name: AppRoutes.authority.name,
            path: AppRoutes.authority.name,
            parentNavigatorKey: _rootNavigatorKey,
            builder: (context, state) =>
                AuthorityRoute(initialControllerId: state.uri.queryParameters["peer"]),
          ),
          GoRoute(
            name: AppRoutes.quickActions.name,
            path: AppRoutes.quickActions.name,
            parentNavigatorKey: _rootNavigatorKey,
            builder: (context, state) => const QuickActionsRoute(),
          ),
          GoRoute(
            name: AppRoutes.miniHud.name,
            path: AppRoutes.miniHud.name,
            parentNavigatorKey: _rootNavigatorKey,
            builder: (context, state) => const MiniHudRoute(),
          ),

          GoRoute(
            name: AppRoutes.profiles.name,
            path: AppRoutes.profiles.name,
            parentNavigatorKey: _rootNavigatorKey,
            builder: (context, state) => const ProfilesRoute(),
            routes: [
              GoRoute(
                name: AppRoutes.profileCreation.name,
                path: "new",
                parentNavigatorKey: _rootNavigatorKey,
                builder: (context, state) =>
                    const ProfileRoute(profileId: null, initiallyEditing: true),
              ),
              GoRoute(
                name: AppRoutes.profile.name,
                path: ":profileId",
                parentNavigatorKey: _rootNavigatorKey,
                builder: (context, state) {
                  final profileId = state.pathParameters["profileId"];
                  return ProfileRoute(profileId: profileId);
                },
                routes: [
                  GoRoute(
                    name: AppRoutes.profileEdit.name,
                    path: "edit",
                    parentNavigatorKey: _rootNavigatorKey,
                    builder: (context, state) {
                      final profileId = state.pathParameters["profileId"];
                      return ProfileRoute(profileId: profileId, initiallyEditing: true);
                    },
                  ),
                ],
              ),
            ],
          ),
        ],
      ),
    ],
  );
});
