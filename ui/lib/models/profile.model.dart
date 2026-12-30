enum ProfileRole {
  owner("Owner"),
  member("Member"),
  guest("Guest");

  final String label;
  const ProfileRole(this.label);

  bool get isAdmin => this == ProfileRole.owner;
}

class Profile {
  final String id;
  final String name;
  final ProfileRole role;

  const Profile({required this.id, required this.name, required this.role});

  Profile copyWith({String? id, String? name, ProfileRole? role}) =>
      Profile(id: id ?? this.id, name: name ?? this.name, role: role ?? this.role);
}
