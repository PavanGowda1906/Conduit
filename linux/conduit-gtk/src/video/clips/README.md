Four 320x320 pictures of one colour, used to test whether a decoder really decodes. Made with:

    ffmpeg -f lavfi -i color=c=0x3366cc:s=320x320:r=30:d=0.2 -frames:v 4 -c:v libx264 -profile:v baseline \
        -preset veryfast -tune zerolatency -pix_fmt yuv420p -x264-params ref=1:info=0:aud=0 \
        -bsf:v "h264_mp4toannexb,filter_units=remove_types=6|9" -f h264 probe.h264
    ffmpeg -f lavfi -i color=c=0x3366cc:s=320x320:r=30:d=0.2 -frames:v 4 -c:v libx265 -pix_fmt yuv420p \
        -x265-params bframes=0:info=0:repeat-headers=1 -bsf:v "filter_units=remove_types=35|39|40" -f hevc probe.h265
