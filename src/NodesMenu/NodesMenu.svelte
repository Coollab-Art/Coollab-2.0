<script>
  import Category from "./Category.svelte"

  const tabs = [
    {
      name: "2D",
      categories: [
        {
          name: "Image",
          nodes: [
            {
              name: "Webcam",
              thumbnail:
                "data:image/webp;base64,UklGRogEAABXRUJQVlA4IHwEAABwGwCdASqWAJYAPm02l0ckIyIhKLhJUIANiWVu4XHg6r7/09+/c4PMueAfSP1z7JP7ZykR9h+l4QdrTdB4QaSyZz5G82glU68Zgnf1J0/lfOgEUn9wTTdY6EABSR2X/t+ZXFvLSksDzfYjJJF+DG9juFo4rxPwX7Yy+koNIG2ARv+5/4ENfg1LxDzTqG9hA+n4SOVbHncKE1HwzhiJ64C98Mu+FrwmWof0YqNdYUtJIlDtrHthJ74fSdhJiTO4MeRBpm3XLoQlWFSfanXuf6fSLhajIWJ/exIz0sWXmTxMEBARKAAA/v9v0LTVfvyb3uA/lXetik80EZsuCCOc/BznZ6PGoyCBKFp6aIsbGHzz8Us/ql3Z7vosQNO/dMkljgvx3Xc/DUGVNv0FIDDoW45Fivw4WW59eLYeFp801jbnr5CtTRQhYWPhkC1gtIq4JlPTjd/4zsxilnua7NiJaS8WmCZNGGSqRC5GplFzK2lX4T23t5iQAbLpPS3MNefy2OgtGcVf7Fozf9HnXxGMHZgDoj7TU6GQyTADyZhbfzbnSxXqSWyhqakCYQd1sJuEXRFNDcdJkp4QGzv6SHe1FhUOgqsLCyb6N3PDOm7S7f2NQUztcPfmHaQ2C3IjjnM8E32SBuojUWr4yX4fou3Cq9awElvrxxoGkuJESLxTZpJAvAnAWHsASiLusX4bC9nPY38BxpfoOCn6N6goNpvWfZi3UkxdPY+7qPuVpGXg8yR/5WxVfE7SogSN4sGA5GOTEz0jGwRshaWkSNoA0Ypk4gf1MyuA0PVWc1ghKKmDpqqWQ4cxpElG6wGSNxDVawEAVmc9NCS60OnmNZPddMClTvQRFC3jDUuw2N5dJGT0JOdqGXlAcoeVxnhTk3x+kjjdNu/MMe5VNFFwF0Adnq4NG7/y2d1EnMQBf+jE6orRE8eDWV6kuIe+PR2+esnERCzAVMQE+3W/A+AZ6i8eGjaJdOtX1KMka87jTNRiYYuaytCUEAiDei4A5lYI79zIxYA2cuPDHUIrESK1kcaen+AQ8KrCovjVVrbl1mYAZS7GZ2oVhv55e2ZpcxwwhvFWX2+8GhqfE6d5IdrAI9xEyWshiozWAYggyw1mON+9IzgQl+t9ug0YmFgjihtIXzBq9vfiCp2Nz+d/5o6cDT1PeIBufXOLZvS9q7F+eNdi/4l6U61YjsoximlNAz77YnfyquBpbZnHR+50EiOuJAHUfe/FyaXHcTJBSG2Gd/qUkW+xqAYMoy/M2EVHfHGFFvqkxwFNFS4/4qQdR17XFRPvFEH6zb3cVjgSIQi26wL0FFOxCMqaXW+TVSEKOcmweubjANRa0fCGW3QUyCZl8fvbYtJYfvM/3nvdU6uRxHQjsHmaF4SbPwHKWowYt/3La270AENUQPxFrf9G6Tw6S5ljkt4aLoHFpyrbzvHyXpizOA+uZNCeaoW1XvrVcTDX3UBA1BkuMWESmFrIUjOM1+Z1kEu2Idu+0/fH5Ug62nsVd+XZmAHRNlotdhRh8SMIAAAAAA==",
            },
            {
              name: "Flat Color Vey long name oulalal",
              thumbnail:
                "https://upload.wikimedia.org/wikipedia/commons/2/2c/Rotating_earth_%28large%29.gif",
            },
            {
              name: "Webcam",
              thumbnail:
                "data:image/webp;base64,UklGRogEAABXRUJQVlA4IHwEAABwGwCdASqWAJYAPm02l0ckIyIhKLhJUIANiWVu4XHg6r7/09+/c4PMueAfSP1z7JP7ZykR9h+l4QdrTdB4QaSyZz5G82glU68Zgnf1J0/lfOgEUn9wTTdY6EABSR2X/t+ZXFvLSksDzfYjJJF+DG9juFo4rxPwX7Yy+koNIG2ARv+5/4ENfg1LxDzTqG9hA+n4SOVbHncKE1HwzhiJ64C98Mu+FrwmWof0YqNdYUtJIlDtrHthJ74fSdhJiTO4MeRBpm3XLoQlWFSfanXuf6fSLhajIWJ/exIz0sWXmTxMEBARKAAA/v9v0LTVfvyb3uA/lXetik80EZsuCCOc/BznZ6PGoyCBKFp6aIsbGHzz8Us/ql3Z7vosQNO/dMkljgvx3Xc/DUGVNv0FIDDoW45Fivw4WW59eLYeFp801jbnr5CtTRQhYWPhkC1gtIq4JlPTjd/4zsxilnua7NiJaS8WmCZNGGSqRC5GplFzK2lX4T23t5iQAbLpPS3MNefy2OgtGcVf7Fozf9HnXxGMHZgDoj7TU6GQyTADyZhbfzbnSxXqSWyhqakCYQd1sJuEXRFNDcdJkp4QGzv6SHe1FhUOgqsLCyb6N3PDOm7S7f2NQUztcPfmHaQ2C3IjjnM8E32SBuojUWr4yX4fou3Cq9awElvrxxoGkuJESLxTZpJAvAnAWHsASiLusX4bC9nPY38BxpfoOCn6N6goNpvWfZi3UkxdPY+7qPuVpGXg8yR/5WxVfE7SogSN4sGA5GOTEz0jGwRshaWkSNoA0Ypk4gf1MyuA0PVWc1ghKKmDpqqWQ4cxpElG6wGSNxDVawEAVmc9NCS60OnmNZPddMClTvQRFC3jDUuw2N5dJGT0JOdqGXlAcoeVxnhTk3x+kjjdNu/MMe5VNFFwF0Adnq4NG7/y2d1EnMQBf+jE6orRE8eDWV6kuIe+PR2+esnERCzAVMQE+3W/A+AZ6i8eGjaJdOtX1KMka87jTNRiYYuaytCUEAiDei4A5lYI79zIxYA2cuPDHUIrESK1kcaen+AQ8KrCovjVVrbl1mYAZS7GZ2oVhv55e2ZpcxwwhvFWX2+8GhqfE6d5IdrAI9xEyWshiozWAYggyw1mON+9IzgQl+t9ug0YmFgjihtIXzBq9vfiCp2Nz+d/5o6cDT1PeIBufXOLZvS9q7F+eNdi/4l6U61YjsoximlNAz77YnfyquBpbZnHR+50EiOuJAHUfe/FyaXHcTJBSG2Gd/qUkW+xqAYMoy/M2EVHfHGFFvqkxwFNFS4/4qQdR17XFRPvFEH6zb3cVjgSIQi26wL0FFOxCMqaXW+TVSEKOcmweubjANRa0fCGW3QUyCZl8fvbYtJYfvM/3nvdU6uRxHQjsHmaF4SbPwHKWowYt/3La270AENUQPxFrf9G6Tw6S5ljkt4aLoHFpyrbzvHyXpizOA+uZNCeaoW1XvrVcTDX3UBA1BkuMWESmFrIUjOM1+Z1kEu2Idu+0/fH5Ug62nsVd+XZmAHRNlotdhRh8SMIAAAAAA==",
            },
            {
              name: "Flat Color",
              thumbnail:
                "https://upload.wikimedia.org/wikipedia/commons/2/2c/Rotating_earth_%28large%29.gif",
            },
            {
              name: "Webcam",
              thumbnail:
                "data:image/webp;base64,UklGRogEAABXRUJQVlA4IHwEAABwGwCdASqWAJYAPm02l0ckIyIhKLhJUIANiWVu4XHg6r7/09+/c4PMueAfSP1z7JP7ZykR9h+l4QdrTdB4QaSyZz5G82glU68Zgnf1J0/lfOgEUn9wTTdY6EABSR2X/t+ZXFvLSksDzfYjJJF+DG9juFo4rxPwX7Yy+koNIG2ARv+5/4ENfg1LxDzTqG9hA+n4SOVbHncKE1HwzhiJ64C98Mu+FrwmWof0YqNdYUtJIlDtrHthJ74fSdhJiTO4MeRBpm3XLoQlWFSfanXuf6fSLhajIWJ/exIz0sWXmTxMEBARKAAA/v9v0LTVfvyb3uA/lXetik80EZsuCCOc/BznZ6PGoyCBKFp6aIsbGHzz8Us/ql3Z7vosQNO/dMkljgvx3Xc/DUGVNv0FIDDoW45Fivw4WW59eLYeFp801jbnr5CtTRQhYWPhkC1gtIq4JlPTjd/4zsxilnua7NiJaS8WmCZNGGSqRC5GplFzK2lX4T23t5iQAbLpPS3MNefy2OgtGcVf7Fozf9HnXxGMHZgDoj7TU6GQyTADyZhbfzbnSxXqSWyhqakCYQd1sJuEXRFNDcdJkp4QGzv6SHe1FhUOgqsLCyb6N3PDOm7S7f2NQUztcPfmHaQ2C3IjjnM8E32SBuojUWr4yX4fou3Cq9awElvrxxoGkuJESLxTZpJAvAnAWHsASiLusX4bC9nPY38BxpfoOCn6N6goNpvWfZi3UkxdPY+7qPuVpGXg8yR/5WxVfE7SogSN4sGA5GOTEz0jGwRshaWkSNoA0Ypk4gf1MyuA0PVWc1ghKKmDpqqWQ4cxpElG6wGSNxDVawEAVmc9NCS60OnmNZPddMClTvQRFC3jDUuw2N5dJGT0JOdqGXlAcoeVxnhTk3x+kjjdNu/MMe5VNFFwF0Adnq4NG7/y2d1EnMQBf+jE6orRE8eDWV6kuIe+PR2+esnERCzAVMQE+3W/A+AZ6i8eGjaJdOtX1KMka87jTNRiYYuaytCUEAiDei4A5lYI79zIxYA2cuPDHUIrESK1kcaen+AQ8KrCovjVVrbl1mYAZS7GZ2oVhv55e2ZpcxwwhvFWX2+8GhqfE6d5IdrAI9xEyWshiozWAYggyw1mON+9IzgQl+t9ug0YmFgjihtIXzBq9vfiCp2Nz+d/5o6cDT1PeIBufXOLZvS9q7F+eNdi/4l6U61YjsoximlNAz77YnfyquBpbZnHR+50EiOuJAHUfe/FyaXHcTJBSG2Gd/qUkW+xqAYMoy/M2EVHfHGFFvqkxwFNFS4/4qQdR17XFRPvFEH6zb3cVjgSIQi26wL0FFOxCMqaXW+TVSEKOcmweubjANRa0fCGW3QUyCZl8fvbYtJYfvM/3nvdU6uRxHQjsHmaF4SbPwHKWowYt/3La270AENUQPxFrf9G6Tw6S5ljkt4aLoHFpyrbzvHyXpizOA+uZNCeaoW1XvrVcTDX3UBA1BkuMWESmFrIUjOM1+Z1kEu2Idu+0/fH5Ug62nsVd+XZmAHRNlotdhRh8SMIAAAAAA==",
            },
            {
              name: "Flat Color",
              thumbnail:
                "https://upload.wikimedia.org/wikipedia/commons/2/2c/Rotating_earth_%28large%29.gif",
            },
            {
              name: "Webcam",
              thumbnail:
                "data:image/webp;base64,UklGRogEAABXRUJQVlA4IHwEAABwGwCdASqWAJYAPm02l0ckIyIhKLhJUIANiWVu4XHg6r7/09+/c4PMueAfSP1z7JP7ZykR9h+l4QdrTdB4QaSyZz5G82glU68Zgnf1J0/lfOgEUn9wTTdY6EABSR2X/t+ZXFvLSksDzfYjJJF+DG9juFo4rxPwX7Yy+koNIG2ARv+5/4ENfg1LxDzTqG9hA+n4SOVbHncKE1HwzhiJ64C98Mu+FrwmWof0YqNdYUtJIlDtrHthJ74fSdhJiTO4MeRBpm3XLoQlWFSfanXuf6fSLhajIWJ/exIz0sWXmTxMEBARKAAA/v9v0LTVfvyb3uA/lXetik80EZsuCCOc/BznZ6PGoyCBKFp6aIsbGHzz8Us/ql3Z7vosQNO/dMkljgvx3Xc/DUGVNv0FIDDoW45Fivw4WW59eLYeFp801jbnr5CtTRQhYWPhkC1gtIq4JlPTjd/4zsxilnua7NiJaS8WmCZNGGSqRC5GplFzK2lX4T23t5iQAbLpPS3MNefy2OgtGcVf7Fozf9HnXxGMHZgDoj7TU6GQyTADyZhbfzbnSxXqSWyhqakCYQd1sJuEXRFNDcdJkp4QGzv6SHe1FhUOgqsLCyb6N3PDOm7S7f2NQUztcPfmHaQ2C3IjjnM8E32SBuojUWr4yX4fou3Cq9awElvrxxoGkuJESLxTZpJAvAnAWHsASiLusX4bC9nPY38BxpfoOCn6N6goNpvWfZi3UkxdPY+7qPuVpGXg8yR/5WxVfE7SogSN4sGA5GOTEz0jGwRshaWkSNoA0Ypk4gf1MyuA0PVWc1ghKKmDpqqWQ4cxpElG6wGSNxDVawEAVmc9NCS60OnmNZPddMClTvQRFC3jDUuw2N5dJGT0JOdqGXlAcoeVxnhTk3x+kjjdNu/MMe5VNFFwF0Adnq4NG7/y2d1EnMQBf+jE6orRE8eDWV6kuIe+PR2+esnERCzAVMQE+3W/A+AZ6i8eGjaJdOtX1KMka87jTNRiYYuaytCUEAiDei4A5lYI79zIxYA2cuPDHUIrESK1kcaen+AQ8KrCovjVVrbl1mYAZS7GZ2oVhv55e2ZpcxwwhvFWX2+8GhqfE6d5IdrAI9xEyWshiozWAYggyw1mON+9IzgQl+t9ug0YmFgjihtIXzBq9vfiCp2Nz+d/5o6cDT1PeIBufXOLZvS9q7F+eNdi/4l6U61YjsoximlNAz77YnfyquBpbZnHR+50EiOuJAHUfe/FyaXHcTJBSG2Gd/qUkW+xqAYMoy/M2EVHfHGFFvqkxwFNFS4/4qQdR17XFRPvFEH6zb3cVjgSIQi26wL0FFOxCMqaXW+TVSEKOcmweubjANRa0fCGW3QUyCZl8fvbYtJYfvM/3nvdU6uRxHQjsHmaF4SbPwHKWowYt/3La270AENUQPxFrf9G6Tw6S5ljkt4aLoHFpyrbzvHyXpizOA+uZNCeaoW1XvrVcTDX3UBA1BkuMWESmFrIUjOM1+Z1kEu2Idu+0/fH5Ug62nsVd+XZmAHRNlotdhRh8SMIAAAAAA==",
            },
            {
              name: "Flat Color",
              thumbnail:
                "https://upload.wikimedia.org/wikipedia/commons/2/2c/Rotating_earth_%28large%29.gif",
            },
          ],
        },
        {
          name: "Shape",
          nodes: [
            {
              name: "Disk",
              thumbnail: "/favicon.ico",
            },
            {
              name: "Star",
              thumbnail: "/favicon.ico",
            },
          ],
        },
      ],
    },
    {
      name: "3D",
      categories: [
        {
          name: "Shape",
          nodes: [
            {
              name: "Sphere",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/1.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/10.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/11.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/13.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/14.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/3.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/5.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/6.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/7.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/8.webp?raw=true",
            },
          ],
        },
        {
          name: "Shape",
          nodes: [
            {
              name: "Sphere",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/1.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/10.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/11.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/13.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/14.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/3.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/5.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/6.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/7.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/8.webp?raw=true",
            },
          ],
        },
        {
          name: "Shape",
          nodes: [
            {
              name: "Sphere",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/1.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/10.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/11.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/13.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/14.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/3.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/5.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/6.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/7.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/8.webp?raw=true",
            },
          ],
        },
        {
          name: "Shape",
          nodes: [
            {
              name: "Sphere",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/1.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/10.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/11.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/13.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/14.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/3.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/5.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/6.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/7.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/8.webp?raw=true",
            },
          ],
        },
        {
          name: "Shape",
          nodes: [
            {
              name: "Sphere",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/1.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/10.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/11.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/13.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/14.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/3.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/5.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/6.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/7.webp?raw=true",
            },
            {
              name: "Cube",
              thumbnail:
                "https://github.com/Coollab-Art/Coollab/blob/main/website/src/components/ImageGrid/Shape%203D/8.webp?raw=true",
            },
          ],
        },
        {
          name: "Shape Modifier",
          nodes: [
            {
              name: "Twist",
              thumbnail: "/favicon.ico",
            },
            {
              name: "Duplicate",
              keywords: ["Repeat"], // TODO
              thumbnail: "/favicon.ico",
            },
          ],
        },
      ],
    },
    {
      name: "Particles",
      categories: [
        {
          name: "Initializers",
          nodes: [
            {
              name: "Explosion",
              thumbnail: "/favicon.ico",
            },
            {
              name: "Random pos",
              thumbnail: "/favicon.ico",
            },
          ],
        },
        {
          name: "Forces",
          nodes: [
            {
              name: "Gravity",
              thumbnail: "/favicon.ico",
            },
            {
              name: "Drag",
              thumbnail: "/favicon.ico",
            },
          ],
        },
      ],
    },
  ]

  let selectedTab = $state(tabs[0])
</script>

<div id="menu">
  <div id="tabs">
    {#each tabs as tab}
      <div
        class="tab"
        class:selectTab={tab.name == selectedTab.name}
        onclick={() => (selectedTab = tab)}
      >
        {tab.name}
      </div>
    {/each}
  </div>
  <div id="categories">
    {#each selectedTab.categories as category}
      <Category name={category.name} nodes={category.nodes} />
    {/each}
  </div>
</div>

<style>
  #menu {
    /* Positioning */
    position: fixed;
    width: calc(100vw - 20px);
    height: calc(100vh - 20px);
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);

    /* Children */
    display: flex;
    flex-direction: row;

    /* Style */
    overflow: hidden;
    background-color: rgba(0, 0, 0, 0.95); /* Slightly transparent black */
    z-index: 9999; /* Ensure it stays on top */
    border-radius: 8px; /* Optional rounded corners */
    box-shadow: 0 0 10px rgba(0, 0, 0, 0.5);
    color: white;
  }

  #tabs {
    background-color: green;
    width: fit-content;
    padding: 5px;
    display: flex;
    flex-direction: column;
    overflow: auto;
  }

  .tab {
    text-align: left;
    cursor: pointer;
  }

  .tab:hover {
    background-color: lightblue;
  }

  .selectTab,
  .selectTab:hover {
    background-color: blue;
  }

  #categories {
    background-color: aqua;
    width: 100%;
    height: 100%;
    overflow: auto;
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    padding: 10px;
    align-items: top;
    justify-items: top;
  }
</style>
