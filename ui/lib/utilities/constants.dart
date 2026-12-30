/// App metadata
const appTitle = "Ọfọ Ozi";
const defaultLocaleLanguage = "en";
const defaultLocaleCountry = "NG";
const appBaseUrl = "https://app.ofo.org/";

/// API flags
const apiNoAuthFlag = "noAuth";

/// API Configuration
// Buffer before expiry to refresh the access token.
const oauthRefreshBuffer = Duration(minutes: 1);
// Max consecutive 401 errors before stopping background refresh.
const unauthorizedErrorsLimit = 3;
// Window duration to rate-limit unauthorized error retries.
const unauthorizedErrorsWindow = Duration(minutes: 5);

/// Validation Constraints
const minPasswordLength = 8;
const minUserNameLength = 3;
const minDisplayNameLength = 1;

/// Functional Limits
const paginationSize = 50;

/// Content Character Limits
const maxPostCharacterCount = 500;
const snippetLength = 200;
const maxCommentCharacterCount = 300;
const maxEventDescriptionLength = 200;

/// Cache Configuration
const httpCacheMemorySizeBytes = 64 * 1024 * 1024; // 64 MiB
const httpCacheDiskSizeBytes = 128 * 1024 * 1024; // 128 MiB

/// Network Timeouts
const connectTimeout = Duration(seconds: 30);
const receiveTimeout = Duration(seconds: 30);
const sendTimeout = Duration(seconds: 60);
