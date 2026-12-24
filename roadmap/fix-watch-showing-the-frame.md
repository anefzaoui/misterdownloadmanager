### Done

- Windows: the freeze watch covers the moment the main window's finished frame is shown, so a
  graphics driver that hangs there is reported and remembered like one that hangs while MDM draws;
  a freeze that ends by itself no longer changes how MDM draws, unless another does within 7 days
  ([#2729](https://github.com/anefzaoui/misterdownloadmanager/issues/2729))
