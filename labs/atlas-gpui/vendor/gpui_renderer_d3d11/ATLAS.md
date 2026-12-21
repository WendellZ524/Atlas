# GPUI D3D11 in Atlas

This directory contains the source, normalized manifest and [Apache 2.0 license](LICENSE-APACHE) from the published [gpui_renderer_d3d11 0.3.0](https://crates.io/crates/gpui_renderer_d3d11/0.3.0) crate. The upstream revision is `531fd5df2f7fb9c6f8406f885c5254dfa5755ba9`. The original crate archive SHA-256 is `45d177a9bb51b2ce8ec40209b89bee463d9571e4cb6844546ee8455512e07447`.

Atlas changed [directx_atlas.rs](src/directx_atlas.rs) and added a regression test in that file. The first shared non-image page of each texture format starts at 512 × 512, the largest possible shared tile. Later pages keep the upstream 1024 × 1024 size. Image pages, dedicated textures, glyph resolution, filtering, swap chains and adapter choice are unchanged.

When upgrading GPUI, recheck the shared tile threshold, allocation and reuse tests, measured memory, glyph-heavy scrolling and packaged notices. Remove the override when upstream provides an equivalent configuration.
