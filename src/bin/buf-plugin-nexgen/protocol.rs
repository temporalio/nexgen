//! Binary wire types generated from the upstream Bufplugin and PluginRPC schemas.

// This subset still includes messages used by callers and by the decoder.
#[allow(dead_code)]
pub(super) mod buf {
    pub mod plugin {
        pub mod check {
            pub mod v1 {
                include!("generated/buf.plugin.check.v1.rs");
            }
        }
        pub mod descriptor {
            pub mod v1 {
                include!("generated/buf.plugin.descriptor.v1.rs");
            }
        }
        pub mod option {
            pub mod v1 {
                include!("generated/buf.plugin.option.v1.rs");
            }
        }
    }
}

#[allow(dead_code)]
pub(super) mod pluginrpc {
    pub mod v1 {
        include!("generated/pluginrpc.v1.rs");
    }
}
