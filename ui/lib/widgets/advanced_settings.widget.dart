import "package:flutter/material.dart";

class AdvancedActionCard extends StatelessWidget {
  final IconData icon;
  final String title;
  final String subtitle;
  final Color highlightColor;
  final VoidCallback onTap;

  const AdvancedActionCard({
    super.key,
    required this.icon,
    required this.title,
    required this.subtitle,
    required this.highlightColor,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final onSurface = Theme.of(context).colorScheme.onSurface;

    return Card(
      margin: EdgeInsets.zero,
      elevation: 0,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
      child: InkWell(
        borderRadius: BorderRadius.circular(14),
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 20, vertical: 16),
          child: Row(
            children: [
              Icon(icon, color: highlightColor, size: 28),
              const SizedBox(width: 16),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(title, style: const TextStyle(fontSize: 18, fontWeight: FontWeight.bold)),
                    Text(
                      subtitle,
                      style: TextStyle(color: onSurface.withValues(alpha: 0.6), fontSize: 14),
                    ),
                  ],
                ),
              ),
              Icon(Icons.chevron_right, color: highlightColor),
            ],
          ),
        ),
      ),
    );
  }
}

class LockedSecretCard extends StatelessWidget {
  final String title;

  const LockedSecretCard({super.key, required this.title});

  @override
  Widget build(BuildContext context) {
    final onSurface = Theme.of(context).colorScheme.onSurface;
    final revealed = title.length > 3 ? "${title.substring(0, 3)}..." : title;

    return Card(
      margin: EdgeInsets.zero,
      elevation: 0,
      color: onSurface.withValues(alpha: 0.05),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 20, vertical: 16),
        child: Row(
          children: [
            Icon(Icons.lock_outline, color: onSurface.withValues(alpha: 0.2), size: 28),
            const SizedBox(width: 16),
            Expanded(
              child: Text(
                revealed,
                style: TextStyle(
                  fontSize: 18,
                  fontWeight: FontWeight.bold,
                  color: onSurface.withValues(alpha: 0.3),
                ),
              ),
            ),
            Text(
              "Locked",
              style: TextStyle(
                color: onSurface.withValues(alpha: 0.2),
                fontSize: 12,
                fontWeight: FontWeight.bold,
              ),
            ),
          ],
        ),
      ),
    );
  }
}
