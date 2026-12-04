# SPDX-License-Identifier: AGPL-3.0-only
import torch
from torch import nn
from torch.nn import functional as F


class Segmenter(nn.Module):
    def __init__(self, channels=12):
        super().__init__()
        self.encoder = nn.Sequential(nn.Conv2d(3, channels, 3, padding=1), nn.ReLU())
        self.bottleneck = nn.Sequential(
            nn.MaxPool2d(2),
            nn.Conv2d(channels, 2 * channels, 3, padding=1),
            nn.ReLU(),
            nn.Conv2d(2 * channels, channels, 3, padding=1),
            nn.ReLU(),
        )
        self.decoder = nn.Sequential(
            nn.Conv2d(2 * channels, channels, 3, padding=1), nn.ReLU(),
            nn.Conv2d(channels, 2, 1),
        )

    def forward(self, images):
        detail = self.encoder(images)
        context = F.interpolate(self.bottleneck(detail), size=detail.shape[-2:], mode="bilinear", align_corners=False)
        return self.decoder(torch.cat((detail, context), dim=1))
