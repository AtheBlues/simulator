# Sim-to-real evaluation

Calibrate the actual camera and record captures across several sessions, layouts, lighting conditions and mounting offsets. Confirm rights and remove unrelated identifying content. Assign splits by capture session and layout before choosing examples or tuning. Annotate a held-out real set with visible line pixels and review ambiguous cases together.

Compare synthetic-only, real-only and synthetic-pretrained models on the same held-out captures. Report foreground IoU and Dice with counts per failure condition. Review gaps, crossings, shadow, glare, blur and occlusion. Check whether predicted masks preserve the track geometry needed by downstream navigation. Treat any live robot trial as separate work.
