### Fixed

- **Linux: drawing with Vulkan starts only the graphics driver it uses** ([#3361](https://github.com/anefzaoui/misterdownloadmanager/issues/3361)): on a
  laptop with two graphics cards, MDM drew on one and kept the other's driver open too, so that
  card never slept, and the unused drivers took up memory.
