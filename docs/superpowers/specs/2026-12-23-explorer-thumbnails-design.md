# Windows Explorer model thumbnails

Show recognizable previews while browsing models with 3D Viewer closed.
Explorer requests and caches a transparent bitmap with the whole model
centered at an angle under neutral lighting. Support GLB, glTF, OBJ, STL,
PLY, 3MF, FBX, NIF and MA. On failure, leave Explorer's normal icon in place.

## Approaches

The approved approach is a Windows thumbnail provider. The existing static
file icon cannot vary by model, and generating previews only when the app
opens a file would miss unseen models.

## Implementation choices

Package the provider with the Windows installer. Keep model parsing outside
Explorer, reuse viewer-scene, and bound rendering work. Use Edit → Preferences
to control previews independently of the default application. Preserve other
providers and remove owned registration on uninstall. Leave cache management
to Windows. Verify framing, alpha, malformed input, registration and cleanup,
and Explorer behavior with the viewer closed.
