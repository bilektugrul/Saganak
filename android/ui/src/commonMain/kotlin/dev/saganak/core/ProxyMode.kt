package dev.saganak.core

enum class ProxyMode { SYSTEM, DIRECT, MANUAL, PAC }

enum class DnsMode { FALLBACK, DOH, SYSTEM }

enum class DnsProvider { CLOUDFLARE, GOOGLE, QUAD9, ADGUARD, NEXTDNS, CUSTOM }

enum class DnsProtocol { HTTPS, TLS, PLAIN }
