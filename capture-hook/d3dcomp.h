#pragma once
#include <dxgi.h> /* SDK header: d3d11.h (22621) does not pull DXGI types in itself */
#include <d3d11.h>
#include "hud.h"

void D3D_Install(void);
void D3D_Remove(void);
void D3D_Arm(UINT w, UINT h);
LONG D3D_Hits(void);
