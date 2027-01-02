using Workerd = import "/workerd/workerd.capnp";

const config :Workerd.Config = (
  services = [
    (name = "web", worker = (
      modules = [(name = "web.js", esModule = embed "web.js")],
      compatibilityDate = "2026-12-01",
      bindings = [
        (name = "KEPT", durableObjectNamespace = "Kept"),
        (name = "NEAR", service = "near"),
        (name = "FILES", service = (name = "files", entrypoint = "AssetWorker")),
      ],
      durableObjectNamespaces = [(className = "Kept", uniqueKey = "kept", enableSql = true)],
      durableObjectStorage = (localDisk = "data"),
    )),
    (name = "files", assets = (path = "assets/web", config = "{}", userWorker = "web")),
    (name = "near", external = (http = ())),
    (name = "data", disk = (writable = true)),
    (name = "internet", network = (allow = ["public"], tlsOptions = (trustBrowserCas = true))),
  ],
  sockets = [(name = "main", service = "web", http = ())],
);
