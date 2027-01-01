### Fixed

- **Windows 7 without desktop composition: a dialog you can resize opens at its full size**
  ([#2733](https://github.com/anefzaoui/misterdownloadmanager/issues/2733)): with a theme that
  draws its own title bar, such a window lost a few pixels as the theme's frame came round it. It
  now keeps its size there, when you choose another theme, and when Windows turns composition on or
  off.
