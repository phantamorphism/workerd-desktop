@0xdbb9ad1f14bf0b36;
using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (services = [(name = "w",worker = .w),(name = "objects",disk = (writable = true))],sockets = [(name = "main",address = "127.0.0.1:0",http = (),service = "w")]);
const w :Workerd.Worker = (modules = [(name = "w.js",esModule = embed "storage-worker.js")],compatibilityDate = "2025-12-01",
 durableObjectNamespaces = [(className = "Box",uniqueKey = "box",enableSql = true)],durableObjectStorage = (localDisk = "objects"),bindings = [(name = "BOX",durableObjectNamespace = "Box")]);
