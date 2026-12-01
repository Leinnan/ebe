/* What vendor/tls needs from OpenSSL that OpenSSL offers only as macros, or that is
   simpler to say in C. */

#include <string.h>
#ifdef _WIN32
#include <windows.h>
#include <wincrypt.h>
#else
#include <unistd.h>
#endif
#include <openssl/err.h>
#include <openssl/ssl.h>
#include <openssl/x509v3.h>

/* TLS 1.2 at least; 1.0 and 1.1 are broken. */
int ebe_tls_set_min_version(SSL_CTX *ctx) {
    return (int)SSL_CTX_set_min_proto_version(ctx, TLS1_2_VERSION);
}

#ifdef _WIN32
/* The certificates the system trusts: OpenSSL's own paths, then Windows' store of root
   certificates, which OpenSSL does not read by itself. */
int ebe_tls_use_system_roots(SSL_CTX *ctx) {
    int ok = SSL_CTX_set_default_verify_paths(ctx);
    HCERTSTORE store = CertOpenSystemStoreW(0, L"ROOT");
    if (store) {
        X509_STORE *trusted = SSL_CTX_get_cert_store(ctx);
        PCCERT_CONTEXT cert = NULL;
        while ((cert = CertEnumCertificatesInStore(store, cert)) != NULL) {
            const unsigned char *der = cert->pbCertEncoded;
            X509 *x509 = d2i_X509(NULL, &der, (long)cert->cbCertEncoded);
            if (x509) {
                if (X509_STORE_add_cert(trusted, x509)) {
                    ok = 1;
                }
                X509_free(x509);
            }
        }
        CertCloseStore(store, 0);
    }
    return ok;
}
#else
/* The certificates the system trusts: OpenSSL's own paths, then the bundle macOS ships. */
int ebe_tls_use_system_roots(SSL_CTX *ctx) {
    int ok = SSL_CTX_set_default_verify_paths(ctx);
    if (access("/etc/ssl/cert.pem", R_OK) == 0) {
        ok = SSL_CTX_load_verify_locations(ctx, "/etc/ssl/cert.pem", NULL) || ok;
    }
    return ok;
}
#endif

/* Check the peer's certificate, and say which host it must be for: a name, which also
   goes in the handshake (SNI), or an IP address. */
int ebe_tls_expect_host(SSL *ssl, const char *host, int is_ip) {
    if (is_ip) {
        return X509_VERIFY_PARAM_set1_ip_asc(SSL_get0_param(ssl), host);
    }
    if (!SSL_set_tlsext_host_name(ssl, host)) {
        return 0;
    }
    return SSL_set1_host(ssl, host);
}

/* Two buffers in memory stand between OpenSSL and the connection, so that it works over any
   stream, waiting or not. */
int ebe_tls_use_memory(SSL *ssl) {
    BIO *in = BIO_new(BIO_s_mem());
    BIO *out = BIO_new(BIO_s_mem());
    if (!in || !out) {
        BIO_free(in);
        BIO_free(out);
        return 0;
    }
    SSL_set_bio(ssl, in, out);
    return 1;
}

/* Bytes that came from the connection, for OpenSSL to read. */
int ebe_tls_feed(SSL *ssl, const void *bytes, int count) {
    return BIO_write(SSL_get_rbio(ssl), bytes, count);
}

/* The connection has ended: OpenSSL's reads now see the end instead of waiting. */
void ebe_tls_input_ended(SSL *ssl) {
    BIO_set_mem_eof_return(SSL_get_rbio(ssl), 0);
}

/* Bytes OpenSSL wrote, to go to the connection; how many were taken. */
int ebe_tls_drain(SSL *ssl, void *buffer, int room) {
    if (BIO_ctrl_pending(SSL_get_wbio(ssl)) == 0) {
        return 0;
    }
    return BIO_read(SSL_get_wbio(ssl), buffer, room);
}

/* The last error OpenSSL queued, as text; empty when there is none. */
void ebe_tls_last_error(char *buffer, size_t room) {
    unsigned long code = ERR_get_error();
    buffer[0] = 0;
    if (code != 0) {
        ERR_error_string_n(code, buffer, room);
    }
    ERR_clear_error();
}

void ebe_tls_clear_errors(void) {
    ERR_clear_error();
}

/* Why the peer's certificate was not trusted; empty when it was. */
const char *ebe_tls_verify_error(SSL *ssl) {
    long result = SSL_get_verify_result(ssl);
    return result == X509_V_OK ? "" : X509_verify_cert_error_string(result);
}

/* The name of the protocol the connection settled on: "TLSv1.3". */
const char *ebe_tls_version(SSL *ssl) {
    return SSL_get_version(ssl);
}

/* Offer HTTP/1.1 in ALPN, so that a server does not pick HTTP/2. */
int ebe_tls_offer_http1(SSL *ssl) {
    static const unsigned char protocols[] = {8, 'h', 't', 't', 'p', '/', '1', '.', '1'};
    return SSL_set_alpn_protos(ssl, protocols, sizeof protocols) == 0;
}
